//! Stock-only history through the real palette in an owned native GPUI window.
use super::startup::capture::{KnownBackEnterFailure, KnownBackMark, Phase, WindowCapture};
use super::{
    ContentSurface, EngineLaunch, HistoryAvailability, StartPage, StreamRoute, TabId,
    bind_chrome_keys, history_press, toolbar,
};
use gpui::{
    AnyWindowHandle, App, AppContext, AsyncApp, Bounds, Entity, FocusHandle, Window, WindowBounds,
    WindowOptions, px, size,
};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Reported,
    Unknown,
}

impl Mode {
    fn history(self, back: bool, forward: bool) -> HistoryAvailability {
        match self {
            Self::Reported => HistoryAvailability::Snapshot { back, forward },
            Self::Unknown => HistoryAvailability::Unknown,
        }
    }
}

pub(super) fn try_run() -> bool {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let (mode, capture_ci) = if args.iter().any(|arg| arg == "--palette-history-controls") {
        (Mode::Reported, false)
    } else if args.iter().any(|arg| arg == "--palette-history-unknown") {
        (Mode::Unknown, false)
    } else if args
        .iter()
        .any(|arg| arg == "--palette-history-controls-capture-ci")
    {
        (Mode::Reported, true)
    } else if args
        .iter()
        .any(|arg| arg == "--palette-history-unknown-capture-ci")
    {
        (Mode::Unknown, true)
    } else {
        return false;
    };
    assert_eq!(args.len(), 1, "run each native palette probe separately");
    assert!(
        std::env::var_os("AETHER_ENGINE_HOST").is_none()
            && std::env::var_os("AETHER_WEBVIEW").is_none()
            && std::env::var_os("AETHER_OWN_WINDOW_CAPTURE_DIR").is_none(),
        "the palette history probe needs the built stock host and no capture override"
    );
    let capture = capture_ci
        .then(|| WindowCapture::palette_from_hosted_ci().expect("private hosted palette capture"));
    let known_back_evidence = mode == Mode::Reported && capture.is_some();
    if known_back_evidence {
        KnownBackMark::ProcessEntry.emit();
    }
    let executable = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../engine-host/target/debug")
        .join(format!(
            "aether-engine-host{}",
            std::env::consts::EXE_SUFFIX
        ))
        .canonicalize()
        .expect("built stock engine host");
    assert!(executable.is_file());
    let host = EngineLaunch {
        executable,
        report_history: mode == Mode::Reported,
    };
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        let options = WindowOptions {
            show: capture.is_some(),
            focus: capture.is_some(),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(640.), px(480.)),
                cx,
            ))),
            ..WindowOptions::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            cx.new(|cx| StartPage::new(TabId::new(1).unwrap(), host, window, cx))
        });
        cx.spawn(async move |cx| {
            match open.await {
                Ok(handle) => {
                    if known_back_evidence {
                        KnownBackMark::OwnedWindow.emit();
                    }
                    finished.set(check(handle.into(), cx, mode, capture).await);
                }
                Err(error) => eprintln!("Opening own stock palette window failed: {error}"),
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(passed.get(), "native stock palette history probe failed");
    println!(
        "{}",
        match mode {
            Mode::Reported => "Aether: stock palette Back/Forward, restored focus and EOF passed",
            Mode::Unknown => "Aether: stock palette left Unknown history unavailable",
        }
    );
    true
}

#[derive(Clone, Copy, Debug)]
enum Direction {
    Back,
    Forward,
}

impl Direction {
    fn label(self) -> &'static str {
        match self {
            Self::Back => "Назад",
            Self::Forward => "Вперёд",
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Attempt {
    Reported(Direction),
    Unknown(Direction),
    Eof(Direction),
}

impl Attempt {
    fn direction(self) -> Direction {
        match self {
            Self::Reported(direction) | Self::Unknown(direction) | Self::Eof(direction) => {
                direction
            }
        }
    }

    fn offered(self) -> bool {
        matches!(self, Self::Reported(_))
    }
}

#[derive(Clone, Copy, Debug)]
enum Stage {
    Startup,
    AddressFocus,
    AddressDraft,
    FirstAbout,
    Open(Attempt),
    Search(Attempt),
    Enter(Attempt),
    Observe(Attempt),
    Dismissed(Attempt),
    Retire,
    Reaping,
}

#[derive(Clone, Copy)]
struct UnknownProbeState {
    surface: ContentSurface,
    frame_present: bool,
    input_present: bool,
    loading: bool,
    about_match: bool,
    history_unknown: bool,
    route_current: bool,
    focus: &'static str,
}

impl UnknownProbeState {
    fn summary(snapshot: Option<Self>) -> String {
        let Some(Self {
            surface,
            frame_present,
            input_present,
            loading,
            about_match,
            history_unknown,
            route_current,
            focus,
        }) = snapshot
        else {
            return "not captured".into();
        };
        format!(
            "surface={surface:?} frame_present={frame_present} input_present={input_present} \
             loading={loading} about_match={about_match} history_unknown={history_unknown} \
             route_current={route_current} focus={focus}"
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UnknownCheckpoint {
    Open,
    Search,
    Capture,
    CaptureStarted,
    Enter,
    EnterAfterCapture,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UnknownPrerequisite {
    Ready,
    WaitingLoad,
    Invalid,
}

impl UnknownCheckpoint {
    fn enter(direction: Direction, capture_started: bool) -> Self {
        if matches!(direction, Direction::Back) && capture_started {
            Self::EnterAfterCapture
        } else {
            Self::Enter
        }
    }

    fn prerequisite(
        self,
        state: UnknownProbeState,
        palette_open: bool,
        zoom_default: bool,
    ) -> UnknownPrerequisite {
        let expects_palette = self != Self::Open;
        let capturing = matches!(self, Self::Capture | Self::CaptureStarted);
        if state.surface != ContentSurface::Live
            || !state.frame_present
            || !state.input_present
            || !state.route_current
            || !state.about_match
            || !state.history_unknown
            || palette_open != expects_palette
            || (expects_palette && state.focus != "palette")
            || (capturing && !zoom_default)
        {
            return UnknownPrerequisite::Invalid;
        }
        if state.loading {
            return if matches!(self, Self::CaptureStarted | Self::EnterAfterCapture) {
                UnknownPrerequisite::Invalid
            } else {
                UnknownPrerequisite::WaitingLoad
            };
        }
        UnknownPrerequisite::Ready
    }
}

struct Probe {
    mode: Mode,
    stage: Stage,
    route: Option<StreamRoute>,
    start: String,
    about: String,
    previous_focus: Option<FocusHandle>,
    before: Option<(String, HistoryAvailability)>,
    unknown_first_about: Option<UnknownProbeState>,
    unknown_before_enter: Option<UnknownProbeState>,
    unknown_wait_logged: Option<UnknownCheckpoint>,
    unknown_capture_started: bool,
    known_back_checkpoint_started: bool,
    known_back_waited_for_load: bool,
    capture: Option<WindowCapture>,
}

fn live(page: &StartPage, address: &str, history: HistoryAvailability) -> bool {
    page.content_surface() == ContentSurface::Live
        && !page.loading
        && page.address == address
        && page.history == history
}

fn require_known_back(
    passes: bool,
    otherwise: KnownBackEnterFailure,
) -> Result<(), KnownBackEnterFailure> {
    passes.then_some(()).ok_or(otherwise)
}

// Keep the predicate groups separate: the fixture asserts palette state before
// looking at the committed page. Later predicates must not be evaluated early.
fn known_back_palette_prerequisite(
    open: bool,
    focused: impl FnOnce() -> bool,
) -> Result<(), KnownBackEnterFailure> {
    require_known_back(open, KnownBackEnterFailure::PaletteClosed)?;
    require_known_back(focused(), KnownBackEnterFailure::SearchFocusLost)
}

fn known_back_content_prerequisite(
    live_surface: bool,
    idle: impl FnOnce() -> bool,
    exact_page: impl FnOnce() -> bool,
    exact_history: impl FnOnce() -> bool,
) -> Result<(), KnownBackEnterFailure> {
    require_known_back(live_surface, KnownBackEnterFailure::SurfaceNotLive)?;
    require_known_back(idle(), KnownBackEnterFailure::Loading)?;
    require_known_back(exact_page(), KnownBackEnterFailure::LocalPageChanged)?;
    require_known_back(exact_history(), KnownBackEnterFailure::HistoryChanged)
}

fn report_known_back_prerequisite(result: Result<(), KnownBackEnterFailure>) -> bool {
    if let Err(reason) = result {
        KnownBackMark::EnterRejected(reason).emit();
    }
    result.is_ok()
}

#[cfg(test)]
mod known_back_prerequisite_tests {
    use super::{
        KnownBackEnterFailure, known_back_content_prerequisite, known_back_palette_prerequisite,
    };
    use std::cell::Cell;

    #[test]
    fn known_back_prerequisites_keep_the_old_gate_and_short_circuit_order() {
        let failures = [
            KnownBackEnterFailure::PaletteClosed,
            KnownBackEnterFailure::SearchFocusLost,
            KnownBackEnterFailure::SurfaceNotLive,
            KnownBackEnterFailure::Loading,
            KnownBackEnterFailure::LocalPageChanged,
            KnownBackEnterFailure::HistoryChanged,
        ];
        for mask in 0_u8..64 {
            let passed = |index: usize| mask & (1_u8 << index) != 0;
            let order = Cell::new(0);
            let check = |index| {
                assert_eq!(order.get(), index, "predicate order for {mask:06b}");
                order.set(index + 1);
                passed(index)
            };
            let result = known_back_palette_prerequisite(check(0), || check(1)).and_then(|()| {
                known_back_content_prerequisite(check(2), || check(3), || check(4), || check(5))
            });
            let expected = (0..failures.len()).find(|&index| !passed(index));
            assert_eq!(
                result,
                expected.map_or(Ok(()), |index| Err(failures[index]))
            );
            let old_gate =
                passed(0) && passed(1) && passed(2) && passed(3) && passed(4) && passed(5);
            assert_eq!(result.is_ok(), old_gate);
            assert_eq!(
                order.get(),
                expected.map_or(failures.len(), |index| index + 1)
            );
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KnownBackCaptureProgress {
    Ready,
    AwaitIdle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KnownBackCaptureFault {
    StaleRoute,
    EngineStatus,
    Prerequisite(KnownBackEnterFailure),
}

struct KnownBackCaptureState {
    route_current: bool,
    live_surface: bool,
    loading: bool,
    exact_page: bool,
    exact_history: bool,
    status_clear: bool,
    checkpoint_started: bool,
}

impl KnownBackCaptureState {
    fn progress(&self) -> Result<KnownBackCaptureProgress, KnownBackCaptureFault> {
        use KnownBackCaptureFault::{EngineStatus, Prerequisite, StaleRoute};
        use KnownBackCaptureProgress::{AwaitIdle, Ready};
        use KnownBackEnterFailure::{HistoryChanged, Loading, LocalPageChanged};

        if !self.route_current {
            return Err(StaleRoute);
        }
        // AE01 also clears loading when it reports an error. A nonempty
        // engine status cannot be the idle observation that releases capture.
        if !self.status_clear {
            return Err(EngineStatus);
        }
        let current = known_back_content_prerequisite(
            self.live_surface,
            || !self.loading,
            || self.exact_page,
            || self.exact_history,
        );
        match current {
            Ok(()) => Ok(Ready),
            Err(Loading) if !self.checkpoint_started => {
                // Loading short-circuited these in the strict gate. Waiting
                // is allowed only on exactly the same committed subject.
                require_known_back(self.exact_page, LocalPageChanged).map_err(Prerequisite)?;
                require_known_back(self.exact_history, HistoryChanged).map_err(Prerequisite)?;
                Ok(AwaitIdle)
            }
            Err(reason) => Err(Prerequisite(reason)),
        }
    }
}

#[cfg(test)]
mod known_back_capture_tests {
    use super::{
        KnownBackCaptureFault, KnownBackCaptureProgress, KnownBackCaptureState,
        KnownBackEnterFailure, known_back_palette_prerequisite,
    };
    use KnownBackCaptureFault::{EngineStatus, Prerequisite, StaleRoute};
    use KnownBackCaptureProgress::{AwaitIdle, Ready};
    use KnownBackEnterFailure::{
        HistoryChanged, Loading, LocalPageChanged, PaletteClosed, SearchFocusLost, SurfaceNotLive,
    };

    const LOADING_ABOUT: KnownBackCaptureState = KnownBackCaptureState {
        route_current: true,
        live_surface: true,
        loading: true,
        exact_page: true,
        exact_history: true,
        status_clear: true,
        checkpoint_started: false,
    };

    #[test]
    fn only_a_settled_same_page_can_proceed_to_the_first_checkpoint() {
        let mut state = LOADING_ABOUT;
        for _ in 0..3 {
            assert_eq!(state.progress(), Ok(AwaitIdle));
        }
        state.loading = false;
        assert_eq!(state.progress(), Ok(Ready));
    }

    #[test]
    fn new_binding_closed_palette_lost_focus_eof_and_changed_page_or_history_cannot_wait() {
        for (mut state, reason) in [
            (
                KnownBackCaptureState {
                    route_current: false,
                    ..LOADING_ABOUT
                },
                StaleRoute,
            ),
            (
                KnownBackCaptureState {
                    live_surface: false,
                    ..LOADING_ABOUT
                },
                Prerequisite(SurfaceNotLive),
            ),
            (
                KnownBackCaptureState {
                    exact_page: false,
                    ..LOADING_ABOUT
                },
                Prerequisite(LocalPageChanged),
            ),
            (
                KnownBackCaptureState {
                    exact_history: false,
                    ..LOADING_ABOUT
                },
                Prerequisite(HistoryChanged),
            ),
        ] {
            assert_eq!(state.progress(), Err(reason));
            state.loading = false;
            assert_eq!(state.progress(), Err(reason));
        }
        for (open, focused, error) in [(false, true, PaletteClosed), (true, false, SearchFocusLost)]
        {
            let result = known_back_palette_prerequisite(open, || focused)
                .map_err(Prerequisite)
                .and_then(|()| LOADING_ABOUT.progress());
            assert_eq!(result, Err(Prerequisite(error)));
        }
    }

    #[test]
    fn same_tick_engine_error_clearing_loading_does_not_authorize_capture() {
        assert_eq!(LOADING_ABOUT.progress(), Ok(AwaitIdle));
        for (loading, checkpoint_started) in [(true, false), (false, false), (false, true)] {
            let state = KnownBackCaptureState {
                loading,
                status_clear: false,
                checkpoint_started,
                ..LOADING_ABOUT
            };
            assert_eq!(state.progress(), Err(EngineStatus));
        }
    }

    #[test]
    fn loading_after_the_first_checkpoint_attempt_is_not_retried() {
        let mut state = KnownBackCaptureState {
            loading: false,
            checkpoint_started: true,
            ..LOADING_ABOUT
        };
        assert_eq!(state.progress(), Ok(Ready));
        state.loading = true;
        assert_eq!(state.progress(), Err(Prerequisite(Loading)));
    }
}

fn has_aria_node(tree: &str, role: &str, label: &str, value: Option<&str>) -> bool {
    // Match the flat aria map of one GPUI 0.3.0 debug node. In particular,
    // a same-named toolbar button is not a palette ListBoxOption.
    let role = format!("\"role\": \"{role}\"");
    let label = format!("\"label\": \"{label}\"");
    let value = value.map(|value| format!("\"value\": \"{value}\""));
    tree.split("\"aria\": {")
        .skip(1)
        .filter_map(|node| node.split_once("\n      }"))
        .any(|(aria, _)| {
            aria.contains(&role)
                && aria.contains(&label)
                && value.as_ref().is_none_or(|value| aria.contains(value))
        })
}

fn observe_palette_ax(window: &Window, attempt: Attempt) {
    // Debugging form of the real AccessKit update; do not make a substitute
    // tree when an owned native window has no active platform adapter.
    let Some(tree) = window.debug_a11y_tree_json() else {
        println!("Aether palette history {attempt:?}: AX not verified (no native tree update)");
        return;
    };
    let label = attempt.direction().label();
    if !has_aria_node(&tree, "Dialog", "Палитра команд", None)
        || !has_aria_node(&tree, "EditableComboBox", "Поиск команды", Some(label))
        || !has_aria_node(&tree, "ListBox", "Доступные команды", None)
    {
        println!(
            "Aether palette history {attempt:?}: AX not verified (no complete current palette update)"
        );
        return;
    }
    assert_eq!(
        has_aria_node(&tree, "ListBoxOption", label, None),
        attempt.offered(),
        "real GPUI AccessKit list exposed an unexpected history choice"
    );
    println!("Aether palette history {attempt:?}: real GPUI AX list checked");
}

impl Probe {
    fn unknown_state(&self, page: &StartPage, window: &Window) -> UnknownProbeState {
        let focus = if page.command_palette.has_focus(window) {
            "palette"
        } else if page.address_focus.is_focused(window) {
            "address"
        } else if page.focus.is_focused(window) {
            "web"
        } else {
            "other-or-none"
        };
        UnknownProbeState {
            surface: page.content_surface(),
            frame_present: page.frame.is_some(),
            input_present: page.input.is_some(),
            loading: page.loading,
            about_match: page.address == self.about,
            history_unknown: page.history == HistoryAvailability::Unknown,
            route_current: self
                .route
                .is_some_and(|route| route.current(&page.registry, page.tab)),
            focus,
        }
    }

    fn unknown_is_ready(
        &mut self,
        checkpoint: UnknownCheckpoint,
        page: &StartPage,
        window: &Window,
    ) -> bool {
        let state = self.unknown_state(page, window);
        let palette_open = page.command_palette.is_open();
        let zoom_default = page.requested_zoom == 100;
        let reason = match checkpoint.prerequisite(state, palette_open, zoom_default) {
            UnknownPrerequisite::Ready => return true,
            UnknownPrerequisite::WaitingLoad if self.unknown_wait_logged == Some(checkpoint) => {
                return false;
            }
            UnknownPrerequisite::WaitingLoad => "waiting-load",
            UnknownPrerequisite::Invalid => "invalid",
        };
        eprintln!(
            "Aether palette Unknown prerequisite checkpoint={checkpoint:?} result={reason} {} \
             palette_open={palette_open} zoom_default={zoom_default}",
            UnknownProbeState::summary(Some(state)),
        );
        assert_ne!(
            reason, "invalid",
            "invalid stock Unknown palette prerequisite"
        );
        self.unknown_wait_logged = Some(checkpoint);
        false
    }

    fn advance(&mut self, entity: Entity<StartPage>, window: &mut Window, cx: &mut App) -> bool {
        let page = entity.read(cx);
        if !matches!(self.stage, Stage::Reaping)
            && let Some(route) = self.route
        {
            assert!(
                route.current(&page.registry, page.tab),
                "stock palette route changed before EOF"
            );
        }
        match self.stage {
            Stage::Startup => {
                let Some(origin) = page.local_address.origin() else {
                    return false;
                };
                if !live(page, origin.as_str(), self.mode.history(false, false)) {
                    return false;
                }
                assert_eq!(origin.scheme(), "http");
                assert_eq!(origin.host_str(), Some("127.0.0.1"));
                assert!(
                    origin.port().is_some()
                        && origin.path() == "/"
                        && origin.username().is_empty()
                        && origin.password().is_none()
                        && origin.query().is_none()
                        && origin.fragment().is_none()
                );
                self.start = origin.to_string();
                self.about = origin
                    .join("about")
                    .expect("built-in About path")
                    .to_string();
                self.route = Some(StreamRoute {
                    binding: page.registry.for_tab(page.tab).expect("live stock binding"),
                    epoch: page.registry.engine_epoch(),
                });
                history_press(window, cx, "ctrl-l", None);
                self.stage = Stage::AddressFocus;
            }
            Stage::AddressFocus if page.address_focus.is_focused(window) => {
                history_press(window, cx, "text", Some(self.about.clone()));
                self.stage = Stage::AddressDraft;
            }
            Stage::AddressDraft if page.address_value() == self.about => {
                history_press(window, cx, "enter", None);
                self.stage = Stage::FirstAbout;
            }
            Stage::FirstAbout if live(page, &self.about, self.mode.history(true, false)) => {
                if self.mode == Mode::Reported && self.capture.is_some() {
                    KnownBackMark::LiveAboutKnownHistory.emit();
                }
                if self.mode == Mode::Unknown {
                    self.unknown_first_about = Some(self.unknown_state(page, window));
                }
                self.stage = Stage::Open(match self.mode {
                    Mode::Reported => Attempt::Reported(Direction::Back),
                    Mode::Unknown => Attempt::Unknown(Direction::Back),
                });
            }
            Stage::Open(attempt) => {
                assert!(!page.command_palette.is_open());
                if matches!(attempt, Attempt::Unknown(_))
                    && !self.unknown_is_ready(UnknownCheckpoint::Open, page, window)
                {
                    return false;
                }
                self.previous_focus =
                    Some(window.focused(cx).expect("focus before opening palette"));
                self.before = Some((page.address.clone(), page.history));
                history_press(window, cx, "ctrl-shift-p", None);
                self.stage = Stage::Search(attempt);
            }
            Stage::Search(attempt) => {
                if matches!(attempt, Attempt::Unknown(_)) {
                    let checkpoint = if self.capture.is_some()
                        && matches!(attempt, Attempt::Unknown(Direction::Back))
                    {
                        if self.unknown_capture_started {
                            UnknownCheckpoint::CaptureStarted
                        } else {
                            UnknownCheckpoint::Capture
                        }
                    } else {
                        UnknownCheckpoint::Search
                    };
                    if !self.unknown_is_ready(checkpoint, page, window) {
                        return false;
                    }
                }
                assert!(page.command_palette.is_open() && page.command_palette.has_focus(window));
                let trace_known_back =
                    matches!(attempt, Attempt::Reported(Direction::Back)) && self.capture.is_some();
                if trace_known_back {
                    KnownBackMark::PaletteSearchFocused.emit();
                }
                if let (Some(capture), Attempt::Unknown(Direction::Back)) =
                    (&mut self.capture, attempt)
                {
                    // Capture the complete unfiltered command list, then still
                    // exercise both of the original negative search/Enter paths.
                    assert!(
                        live(page, &self.about, HistoryAvailability::Unknown)
                            && page.requested_zoom == 100
                    );
                    // Once the receipt can be scheduled, a new load is a
                    // hard failure, not another wait or an acceptable PNG.
                    self.unknown_capture_started = true;
                    if !capture
                        .palette_checkpoint(Phase::Unknown, window, page.toolbar_density.metrics())
                        .expect("Unknown palette capture")
                    {
                        return false;
                    }
                }
                history_press(window, cx, "text", Some(attempt.direction().label().into()));
                if trace_known_back {
                    // This only means the test dispatch and its paired KeyUp returned.
                    KnownBackMark::SearchDispatchReturned.emit();
                }
                self.stage = Stage::Enter(attempt);
            }
            Stage::Enter(attempt) => {
                let first_known_back = !self.known_back_checkpoint_started
                    && matches!(attempt, Attempt::Reported(Direction::Back))
                    && self.capture.is_some();
                if first_known_back && !self.known_back_waited_for_load {
                    // Keep the focus/live assertions below as the next distinct checkpoint.
                    KnownBackMark::EnterStageReached.emit();
                }
                if let Attempt::Unknown(direction) = attempt {
                    // This Back reaches Enter only after the capture ACK.
                    // A late LOAD then invalidates this captured attempt;
                    // a separate noncaptured probe may still await idle.
                    let checkpoint =
                        UnknownCheckpoint::enter(direction, self.unknown_capture_started);
                    if !self.unknown_is_ready(checkpoint, page, window) {
                        return false;
                    }
                }
                let classify = cfg!(windows) && first_known_back;
                let palette_ready = if classify {
                    report_known_back_prerequisite(known_back_palette_prerequisite(
                        page.command_palette.is_open(),
                        || page.command_palette.has_focus(window),
                    ))
                } else {
                    page.command_palette.is_open() && page.command_palette.has_focus(window)
                };
                assert!(
                    palette_ready,
                    "assertion failed: page.command_palette.is_open() && page.command_palette.has_focus(window)"
                );
                if let (Some(capture), Attempt::Reported(direction)) = (&mut self.capture, attempt)
                {
                    let (phase, address, history) = match direction {
                        Direction::Back => (
                            Phase::KnownBack,
                            &self.about,
                            self.mode.history(true, false),
                        ),
                        Direction::Forward => (
                            Phase::KnownForward,
                            &self.start,
                            self.mode.history(false, true),
                        ),
                    };
                    let page_ready = if phase == Phase::KnownBack {
                        let same_route = self
                            .route
                            .is_some_and(|route| route.current(&page.registry, page.tab));
                        let state = KnownBackCaptureState {
                            route_current: same_route,
                            live_surface: page.content_surface() == ContentSurface::Live,
                            loading: page.loading,
                            exact_page: page.address == address.as_str(),
                            exact_history: page.history == history,
                            status_clear: page.status.is_empty(),
                            checkpoint_started: self.known_back_checkpoint_started,
                        };
                        match state.progress() {
                            Ok(KnownBackCaptureProgress::Ready) => true,
                            Ok(KnownBackCaptureProgress::AwaitIdle) => {
                                // Revalidate in the existing loop without advancing
                                // this stage, starting capture, or sending Enter.
                                self.known_back_waited_for_load = true;
                                return false;
                            }
                            Err(KnownBackCaptureFault::Prerequisite(reason)) if classify => {
                                report_known_back_prerequisite(Err(reason))
                            }
                            Err(_) => false,
                        }
                    } else {
                        live(page, address, history)
                    };
                    assert!(page_ready, "assertion failed: live(page, address, history)");
                    if phase == Phase::KnownBack && !self.known_back_checkpoint_started {
                        self.known_back_checkpoint_started = true;
                        KnownBackMark::BeforeCheckpoint.emit();
                    }
                    if !capture
                        .palette_checkpoint(phase, window, page.toolbar_density.metrics())
                        .expect("Known palette capture")
                    {
                        return false;
                    }
                }
                observe_palette_ax(window, attempt);
                if matches!(attempt, Attempt::Unknown(_)) {
                    self.unknown_before_enter = Some(self.unknown_state(page, window));
                }
                history_press(window, cx, "enter", None);
                self.stage = Stage::Observe(attempt);
            }
            Stage::Observe(attempt @ Attempt::Reported(direction)) => {
                assert!(
                    !page.command_palette.is_open(),
                    "available palette history did not run"
                );
                let (address, history) = match direction {
                    Direction::Back => (&self.start, self.mode.history(false, true)),
                    Direction::Forward => (&self.about, self.mode.history(true, false)),
                };
                if live(page, address, history) {
                    self.assert_focus_restored(window);
                    println!(
                        "Aether palette history {attempt:?}: committed local page and restored focus"
                    );
                    self.stage = match direction {
                        Direction::Back => Stage::Open(Attempt::Reported(Direction::Forward)),
                        Direction::Forward => Stage::Retire,
                    };
                }
            }
            Stage::Observe(attempt) => {
                assert!(
                    page.command_palette.is_open() && page.command_palette.has_focus(window),
                    "unavailable direction unexpectedly ran or dismissed the palette: {attempt:?}"
                );
                let (before_address, before_history) =
                    self.before.as_ref().expect("pre-query state");
                assert_eq!(page.address, *before_address);
                assert_eq!(page.history, *before_history);
                match attempt {
                    Attempt::Unknown(_) => {
                        assert!(
                            live(page, &self.about, HistoryAvailability::Unknown),
                            "Unknown palette history did not retain its settled About state \
                             ({attempt:?}): first_about=[{}], before_enter=[{}], observe=[{}]",
                            UnknownProbeState::summary(self.unknown_first_about),
                            UnknownProbeState::summary(self.unknown_before_enter),
                            UnknownProbeState::summary(Some(self.unknown_state(page, window))),
                        );
                    }
                    Attempt::Eof(_) => {
                        assert_eq!(page.content_surface(), ContentSurface::Unavailable)
                    }
                    Attempt::Reported(_) => unreachable!(),
                }
                history_press(window, cx, "escape", None);
                self.stage = Stage::Dismissed(attempt);
            }
            Stage::Dismissed(attempt) => {
                assert!(!page.command_palette.is_open());
                self.assert_focus_restored(window);
                println!(
                    "Aether palette history {attempt:?}: Enter did not invoke the unavailable direction"
                );
                self.stage = match attempt {
                    Attempt::Unknown(Direction::Back) => {
                        Stage::Open(Attempt::Unknown(Direction::Forward))
                    }
                    Attempt::Unknown(Direction::Forward) => Stage::Retire,
                    Attempt::Eof(Direction::Back) => Stage::Open(Attempt::Eof(Direction::Forward)),
                    Attempt::Eof(Direction::Forward) => return true,
                    Attempt::Reported(_) => unreachable!(),
                };
            }
            Stage::Retire => {
                entity.update(cx, |page, cx| {
                    drop(page.input.take());
                    cx.notify();
                });
                self.stage = Stage::Reaping;
            }
            Stage::Reaping
                if page.restart_ready
                    && page.input.is_none()
                    && page.frame.is_none()
                    && page.registry.for_tab(page.tab).is_none() =>
            {
                self.route = None;
                if self.mode == Mode::Unknown {
                    return true;
                }
                // Place focus on the surviving native chrome, not the retired view.
                let address = page.address_focus.clone();
                window.focus(&address, cx);
                self.stage = Stage::Open(Attempt::Eof(Direction::Back));
            }
            _ => {}
        }
        false
    }

    fn assert_focus_restored(&self, window: &Window) {
        assert!(
            self.previous_focus
                .as_ref()
                .is_some_and(|focus| focus.is_focused(window)),
            "palette did not restore its previous focus"
        );
    }
}

async fn check(
    handle: AnyWindowHandle,
    cx: &mut AsyncApp,
    mode: Mode,
    capture: Option<WindowCapture>,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(22);
    let mut probe = Probe {
        mode,
        stage: Stage::Startup,
        route: None,
        start: String::new(),
        about: String::new(),
        previous_focus: None,
        before: None,
        unknown_first_about: None,
        unknown_before_enter: None,
        unknown_wait_logged: None,
        unknown_capture_started: false,
        known_back_checkpoint_started: false,
        known_back_waited_for_load: false,
        capture,
    };
    while Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
        match handle.update(cx, |view, window, cx| {
            window.draw(cx).clear(cx);
            probe.advance(view.downcast::<StartPage>().unwrap(), window, cx)
        }) {
            Ok(true) => return true,
            Ok(false) => {}
            Err(error) => {
                eprintln!("Own palette history window update failed: {error}");
                return false;
            }
        }
    }
    eprintln!("Native palette history probe deadline: {:?}", probe.stage);
    false
}

#[cfg(test)]
mod unknown_probe_state_tests {
    use super::{
        ContentSurface, Direction, UnknownCheckpoint, UnknownPrerequisite, UnknownProbeState,
    };

    fn about() -> UnknownProbeState {
        UnknownProbeState {
            surface: ContentSurface::Live,
            frame_present: true,
            input_present: true,
            loading: false,
            about_match: true,
            history_unknown: true,
            route_current: true,
            focus: "palette",
        }
    }

    #[test]
    fn waits_on_the_same_about_load_without_opening_capturing_or_entering_early() {
        let mut state = about();
        state.focus = "address";
        assert_eq!(
            UnknownCheckpoint::Open.prerequisite(state, false, true),
            UnknownPrerequisite::Ready,
        );
        // A separate LOAD may arrive after the confirmed About URL and the
        // earlier idle snapshot, before any palette input is accepted.
        state.loading = true;
        assert_eq!(
            UnknownCheckpoint::Open.prerequisite(state, false, true),
            UnknownPrerequisite::WaitingLoad,
        );
        state.focus = "palette";
        for phase in [
            UnknownCheckpoint::Search,
            UnknownCheckpoint::Capture,
            UnknownCheckpoint::Enter,
        ] {
            assert_eq!(
                phase.prerequisite(state, true, true),
                UnknownPrerequisite::WaitingLoad,
            );
        }
        state.loading = false;
        for phase in [
            UnknownCheckpoint::Search,
            UnknownCheckpoint::Capture,
            UnknownCheckpoint::Enter,
        ] {
            assert_eq!(
                phase.prerequisite(state, true, true),
                UnknownPrerequisite::Ready,
            );
        }
    }

    #[test]
    fn non_loading_invariants_fail_fast_even_while_loading() {
        let state = UnknownProbeState {
            loading: true,
            ..about()
        };
        for broken in [
            UnknownProbeState {
                route_current: false,
                ..state
            },
            UnknownProbeState {
                about_match: false,
                ..state
            },
            UnknownProbeState {
                history_unknown: false,
                ..state
            },
            UnknownProbeState {
                frame_present: false,
                ..state
            },
            UnknownProbeState {
                input_present: false,
                ..state
            },
            UnknownProbeState {
                surface: ContentSurface::Unavailable,
                ..state
            },
            UnknownProbeState {
                focus: "address",
                ..state
            },
        ] {
            assert_eq!(
                UnknownCheckpoint::Enter.prerequisite(broken, true, true),
                UnknownPrerequisite::Invalid,
            );
        }
        assert_eq!(
            UnknownCheckpoint::Search.prerequisite(state, false, true),
            UnknownPrerequisite::Invalid,
        );
    }

    #[test]
    fn late_load_after_capture_ack_rejects_enter_only_for_that_back_attempt() {
        let captured = UnknownCheckpoint::enter(Direction::Back, true);
        assert_eq!(captured, UnknownCheckpoint::EnterAfterCapture);
        assert_eq!(
            captured.prerequisite(about(), true, true),
            UnknownPrerequisite::Ready,
        );
        let late_load = UnknownProbeState {
            loading: true,
            ..about()
        };
        assert_eq!(
            captured.prerequisite(late_load, true, true),
            UnknownPrerequisite::Invalid,
        );
        for uncaptured in [
            UnknownCheckpoint::enter(Direction::Back, false),
            UnknownCheckpoint::enter(Direction::Forward, true),
        ] {
            assert_eq!(uncaptured, UnknownCheckpoint::Enter);
            assert_eq!(
                uncaptured.prerequisite(late_load, true, true),
                UnknownPrerequisite::WaitingLoad,
            );
        }
    }

    #[test]
    fn never_publishes_an_unsettled_or_nondefault_zoom_capture() {
        let loading = UnknownProbeState {
            loading: true,
            ..about()
        };
        assert_eq!(
            UnknownCheckpoint::CaptureStarted.prerequisite(loading, true, true),
            UnknownPrerequisite::Invalid,
        );
        for phase in [
            UnknownCheckpoint::Capture,
            UnknownCheckpoint::CaptureStarted,
        ] {
            assert_eq!(
                phase.prerequisite(loading, true, false),
                UnknownPrerequisite::Invalid,
            );
            assert_eq!(
                phase.prerequisite(about(), true, false),
                UnknownPrerequisite::Invalid,
            );
            assert_eq!(
                phase.prerequisite(about(), true, true),
                UnknownPrerequisite::Ready,
            );
        }
    }

    #[test]
    fn unknown_state_summary_only_contains_categories_and_booleans() {
        let snapshot = UnknownProbeState {
            surface: ContentSurface::Live,
            frame_present: true,
            input_present: true,
            loading: true,
            about_match: true,
            history_unknown: true,
            route_current: true,
            focus: "palette",
        };
        assert_eq!(UnknownProbeState::summary(None), "not captured");
        assert_eq!(
            UnknownProbeState::summary(Some(snapshot)),
            "surface=Live frame_present=true input_present=true loading=true about_match=true \
             history_unknown=true route_current=true focus=palette"
        );
    }
}

#[cfg(test)]
mod ax_tests {
    use super::has_aria_node;

    #[test]
    fn only_a_matching_native_node_counts_not_a_similar_label_elsewhere() {
        // Parser unit input only. Native observations use the real tree update.
        let debug_shape = r#"{
  "nodes": {
    "a": {
      "aria": {
        "label": "Назад",
        "role": "Button"
      }
    },
    "b": {
      "aria": {
        "label": "Вперёд",
        "role": "ListBoxOption"
      }
    },
    "c": {
      "aria": {
        "label": "Поиск команды",
        "role": "EditableComboBox",
        "value": "Вперёд"
      }
    }
  }
}"#;
        assert!(!has_aria_node(debug_shape, "ListBoxOption", "Назад", None));
        assert!(has_aria_node(debug_shape, "ListBoxOption", "Вперёд", None));
        assert!(has_aria_node(
            debug_shape,
            "EditableComboBox",
            "Поиск команды",
            Some("Вперёд")
        ));
        assert!(!has_aria_node(
            debug_shape,
            "EditableComboBox",
            "Поиск команды",
            Some("Назад")
        ));
    }
}
