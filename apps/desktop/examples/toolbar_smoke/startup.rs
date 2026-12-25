//! Drive the actual browser toolbar on its own native test window.
use super::{
    App, ContentSurface, EngineLaunch, HistoryAvailability, StartPage, StreamRoute,
    SurfaceMeasurement, TabId, Window, bind_chrome_keys, history_press, toolbar,
};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, FocusHandle, MouseButton, MouseDownEvent,
    MouseUpEvent, PlatformInput, WindowBounds, WindowOptions, point, px, size,
};
use render_bridge::control::{Control, PAGE_SCROLL_KEYS_ARG};
use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::rc::Rc;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

#[path = "startup_capture.rs"]
pub(super) mod capture;
#[path = "startup_fixture.rs"]
mod fixture;

const PASSED: &str = "Aether: first-frame toolbar focus and AE01 input gates passed";
const STOCK_SHAPED_HISTORY: HistoryAvailability = HistoryAvailability::Snapshot {
    back: true,
    forward: true,
};

fn hosted_windows_fixture(
    target_windows: bool,
    github_actions: Option<&OsStr>,
    runner_os: Option<&OsStr>,
    runner_environment: Option<&OsStr>,
) -> bool {
    target_windows
        && github_actions == Some(OsStr::new("true"))
        && runner_os == Some(OsStr::new("Windows"))
        && runner_environment == Some(OsStr::new("github-hosted"))
}

#[derive(Clone, Copy, Debug)]
struct NativePlacement {
    width: f32,
    height: f32,
    scale: f32,
    visible: bool,
    active: bool,
}

impl NativePlacement {
    fn covers_navigation_strip(self, button_width: f32, toolbar_height: f32) -> bool {
        // Match the left inset, three buttons and two gaps used by the click probe.
        let strip_width = 8. + 3. * button_width + 2. * 4.;
        self.visible
            && self.active
            && self.width.is_finite()
            && self.height.is_finite()
            && self.scale.is_finite()
            && self.width >= strip_width
            && self.height >= toolbar_height
            && self.scale > 0.
    }
}

fn check_native_placement(
    window: &Window,
    button_width: f32,
    toolbar_height: f32,
    checkpoint: &'static str,
    blocked: &mut Option<(&'static str, NativePlacement)>,
) -> bool {
    let size = window.viewport_size();
    let placement = NativePlacement {
        width: size.width.into(),
        height: size.height.into(),
        scale: window.scale_factor(),
        visible: window.is_visible(),
        active: window.is_window_active(),
    };
    if !placement.covers_navigation_strip(button_width, toolbar_height) {
        *blocked = Some((checkpoint, placement));
        return false;
    }
    *blocked = None;
    println!("Aether startup toolbar Windows CI {checkpoint} native placement: {placement:?}");
    true
}

#[cfg(windows)]
fn windows_animation_sample() -> Option<bool> {
    use windows::UI::ViewManagement::UISettings;

    UISettings::new()
        .and_then(|settings| settings.AnimationsEnabled())
        .ok()
}

#[cfg(any(windows, test))]
fn expected_startup_motion(
    forced: bool,
    before: Option<bool>,
    after: Option<bool>,
) -> Option<bool> {
    before
        .filter(|enabled| Some(*enabled) == after)
        .map(|enabled| forced || !enabled)
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MotionProof {
    Awaiting,
    MustSkip,
    Registered,
    Quitting,
    Revoked,
    NotObserved,
    Invalid,
}

#[cfg(windows)]
impl MotionProof {
    fn advance(self, event: toolbar::motion::Lifecycle) -> Self {
        use toolbar::motion::Lifecycle;
        match (self, event) {
            (Self::Awaiting, Lifecycle::Registered) => Self::Registered,
            (Self::Registered, Lifecycle::Quitting) => Self::Quitting,
            (Self::Quitting, Lifecycle::Revoked) => Self::Revoked,
            (Self::Awaiting | Self::MustSkip, Lifecycle::NotObserved) => Self::NotObserved,
            _ => Self::Invalid,
        }
    }
}

fn is_fixture_launch(args: impl Iterator<Item = OsString>) -> bool {
    args.eq(["--stream", "--history-availability", PAGE_SCROLL_KEYS_ARG])
}

pub(super) fn try_run() -> bool {
    if is_fixture_launch(std::env::args_os().skip(1)) {
        fixture::serve(&mut std::io::stdin().lock(), &mut std::io::stdout().lock())
            .expect("local AE01 toolbar fixture");
        return true;
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let capture_ci = args.iter().any(|arg| arg == "--startup-toolbar-capture-ci");
    let windows_ci = (capture_ci && cfg!(windows))
        || args
            .iter()
            .any(|arg| arg == "--startup-toolbar-navigation-windows-ci");
    if !capture_ci && !windows_ci && !args.iter().any(|arg| arg == "--startup-toolbar-navigation") {
        return false;
    }
    assert_eq!(args.len(), 1, "the native startup probe is its own mode");
    if windows_ci {
        assert!(
            hosted_windows_fixture(
                cfg!(windows),
                std::env::var_os("GITHUB_ACTIONS").as_deref(),
                std::env::var_os("RUNNER_OS").as_deref(),
                std::env::var_os("RUNNER_ENVIRONMENT").as_deref(),
            ),
            "the visible toolbar fixture requires a GitHub-hosted Windows runner"
        );
    }
    assert!(
        std::env::var_os("AETHER_ENGINE_HOST").is_none()
            && std::env::var_os("AETHER_WEBVIEW").is_none(),
        "the startup probe only accepts its own fixture child"
    );

    let capture = capture_ci
        .then(|| capture::WindowCapture::from_hosted_ci().expect("private hosted toolbar capture"));
    let host = EngineLaunch {
        executable: std::env::current_exe().expect("owned toolbar smoke executable"),
        report_history: true,
    };
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    #[cfg(windows)]
    let motion_proof = Rc::new(Cell::new(MotionProof::Awaiting));
    #[cfg(windows)]
    let owned_motion = motion_proof.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        // Observe only the ordinary hosted Windows proof, not the capture
        // run or the user's desktop. Do not log either preference sample.
        #[cfg(windows)]
        let motion_sample = (windows_ci && !capture_ci).then(|| {
            let forced = cx.reduce_motion()
                || std::env::var_os("AETHER_REDUCE_MOTION").as_deref() == Some(OsStr::new("1"));
            (forced, windows_animation_sample())
        });
        #[cfg(not(windows))]
        toolbar::initialize_motion(cx);
        #[cfg(windows)]
        if let Some((forced, before)) = motion_sample {
            if forced {
                owned_motion.set(MotionProof::MustSkip);
            }
            let observe = move |event| owned_motion.set(owned_motion.get().advance(event));
            toolbar::motion::initialize_observing(cx, observe.clone());
            // The same real App must not create a second registration.
            toolbar::motion::initialize_observing(cx, observe);
            match expected_startup_motion(forced, before, windows_animation_sample()) {
                Some(expected) => {
                    assert!(
                        cx.reduce_motion() == expected,
                        "Windows startup motion did not match the stable WinRT samples"
                    );
                    println!("Aether: Windows native startup motion preference matched");
                }
                None => println!(
                    "Aether: Windows native startup motion preference not observed (WinRT changed or unavailable)"
                ),
            }
        } else {
            toolbar::initialize_motion(cx);
        }
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(840.), px(480.)),
                cx,
            ))),
            ..WindowOptions::default()
        };
        // Apply Windows' native placement on open with the default show/focus.
        // Do not call activate_window: GPUI's Windows implementation injects Alt.
        if !windows_ci && capture.is_none() {
            options.show = false;
            options.focus = false;
        }
        let open = cx.open_window(options, move |window, cx| {
            cx.new(|cx| StartPage::new(TabId::new(1).unwrap(), host, window, cx))
        });
        cx.spawn(async move |cx| {
            match open.await {
                Ok(handle) => {
                    let handle: AnyWindowHandle = handle.into();
                    #[cfg(windows)]
                    if !windows_ci && capture.is_none() {
                        // An owned *hidden* Windows HWND otherwise has no usable
                        // client extent. Never change placement or capture on hosted runs.
                        handle.update(cx, |_, window, _| window.resize(size(px(640.), px(480.))))
                            .expect("size own hidden local startup fixture");
                    }
                    finished.set(check(handle, cx, windows_ci, capture).await);
                }

                Err(error) => eprintln!("Opening own startup toolbar window failed: {error}"),
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(passed.get(), "native first-frame toolbar smoke failed");
    #[cfg(windows)]
    if windows_ci && !capture_ci {
        match motion_proof.get() {
            MotionProof::Revoked => {
                println!("Aether: Windows owned motion register, quit and revoke passed")
            }
            MotionProof::NotObserved => {
                println!("Aether: Windows owned motion lifecycle not observed")
            }
            _ => panic!("Windows owned motion subscription lifecycle was not completed once"),
        }
    }
    println!("{PASSED}");
    true
}

#[derive(Debug, PartialEq, Eq)]
enum Stage {
    WaitingForHeld,
    CheckingHeld,
    WaitingForFrame,
    CheckingReady,
    Reaping,
}

fn toolbar_stops(
    window: &mut Window,
    cx: &mut App,
    address: &FocusHandle,
    web: &FocusHandle,
) -> Option<Vec<Option<FocusHandle>>> {
    window.focus(address, cx);
    let mut toolbar = Vec::new();
    for _ in 0..16 {
        history_press(window, cx, "tab", None);
        if !web.is_focused(window) {
            toolbar.push(window.focused(cx));
        }
        if address.is_focused(window) {
            return Some(toolbar);
        }
    }
    None
}

struct PointerAudit<'a> {
    sender: &'a SyncSender<Control>,
    tab_focus: [Option<&'a FocusHandle>; 3],
}

fn click_navigation_strip(
    window: &mut Window,
    cx: &mut App,
    width: f32,
    height: f32,
    audit: Option<PointerAudit<'_>>,
) {
    for (index, column) in [0., 1., 2.].into_iter().enumerate() {
        let position = point(px(8. + width / 2. + column * (width + 4.)), px(height / 2.));
        let before = audit.as_ref().and_then(|_| window.focused(cx));
        let down = window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        let at_down = audit.as_ref().and_then(|_| window.focused(cx));
        let up = window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        if let Some(audit) = &audit {
            let target = fixture::POINTER_TARGETS[index];
            let after = window.focused(cx);
            let expected = audit.tab_focus[index];
            println!(
                "Aether startup toolbar ready pointer {target}: logical_point={position:?} \
                 tab_focus={expected:?} before={before:?} down={at_down:?} up={after:?} \
                 matches_tab_on_down={} down_default_prevented={} up_default_prevented={}",
                expected.is_some_and(|handle| at_down.as_ref() == Some(handle)),
                down.default_prevented,
                up.default_prevented,
            );
            // FIFO observation only: the same next click is dispatched without
            // waiting for an acknowledgement or retrying any input.
            audit
                .sender
                .try_send(Control::Text(fixture::POINTER_FENCES[index]))
                .expect("ready pointer FIFO fence");
        }
    }
}

fn probe_wait_reasons(window: &Window) {
    let Some(update) = window.debug_a11y_tree_json() else {
        println!("Aether startup toolbar: AX unavailable (no native adapter tree update)");
        return;
    };
    for reason in [
        "Назад недоступно: страница ещё не отображается",
        "Вперёд недоступно: страница ещё не отображается",
        "Обновить страницу нельзя: страница ещё не отображается",
    ] {
        assert!(
            update.contains(&format!("\"label\": \"{reason}\"")),
            "native GPUI AccessKit update lacked the wait reason: {reason}"
        );
    }
    println!("Aether startup toolbar: three wait labels found in the real GPUI AccessKit update");
}

async fn check(
    handle: AnyWindowHandle,
    cx: &mut AsyncApp,
    windows_ci: bool,
    mut capture: Option<capture::WindowCapture>,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(22);
    let mut stage = Stage::WaitingForHeld;
    let mut route: Option<StreamRoute> = None;
    let mut held_stops = None;
    let mut blocked_placement = None;
    while Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
        let result = handle.update(cx, |view, window, cx| {
            window.draw(cx).clear(cx);
            let entity = view.downcast::<StartPage>().unwrap();
            let page = entity.read(cx);
            if stage == Stage::Reaping {
                return (page.restart_ready && page.input.is_none()
                    && page.frame.is_none() && page.registry.for_tab(page.tab).is_none())
                    .then_some(true);
            }
            if let Some(original) = route
                && !original.current(&page.registry, page.tab)
            {
                eprintln!("The fixture stream retired early; stage={stage:?}");
                return Some(false);
            }
            match stage {
                Stage::WaitingForHeld if page.page_title == fixture::HOLDING
                    && page.history == STOCK_SHAPED_HISTORY =>
                {
                    assert!(page.content_surface() == ContentSurface::AwaitingFrame && page.frame.is_none());
                    let metrics = page.toolbar_density.metrics();
                    if windows_ci && !check_native_placement(
                        window, metrics.button, metrics.height, "held", &mut blocked_placement,
                    ) {
                        return None;
                    }
                    let sender = page.input.as_ref().expect("live waiting stream").clone();
                    route = Some(StreamRoute {
                        binding: page.registry.for_tab(page.tab).expect("waiting route binding"),
                        epoch: page.registry.engine_epoch(),
                    });
                    let (address, web) = (page.address_focus.clone(), page.focus.clone());
                    probe_wait_reasons(window);
                    held_stops = Some(toolbar_stops(window, cx, &address, &web)
                        .expect("waiting toolbar Tab cycle").len());
                    click_navigation_strip(window, cx, metrics.button, metrics.height, None);
                    for key in ["ctrl-r", "f5", "alt-left", "alt-right"] {
                        history_press(window, cx, key, None);
                    }
                    // Ordered behind real input through the same bounded FIFO.
                    sender.try_send(Control::Text(fixture::PRE_AUDIT)).expect("held FIFO audit");
                    stage = Stage::CheckingHeld;
                }
                Stage::CheckingHeld if page.page_title == fixture::PRE_OK => {
                    assert!(page.content_surface() == ContentSurface::AwaitingFrame && page.frame.is_none());
                    if page.title_changed {
                        window.refresh();
                        return None;
                    }
                    assert_eq!(aether::sidebar::confirmed_tab_title(&page.page_title), fixture::PRE_OK);
                    let native = window.window_title();
                    if !native.is_empty() {
                        assert_eq!(native, "Aether · toolbar fixture: held input audit passed");
                    }

                    // The Windows hidden fixture does not have a usable platform viewport.
                    // Linux and the existing owned Windows hosted window both measure here.
                    if windows_ci || !cfg!(windows) {
                        let area = page.bounds.get();
                        assert!(SurfaceMeasurement::from_logical(
                            area.size.width.into(), area.size.height.into(), page.scale.get(),
                        ).is_some(), "usable WebContent viewport before the first frame");
                    }
                    assert_eq!(page.last_size.get(), (0, 0, 0), "held measurement must not send resize");
                    if let Some(capture) = &mut capture
                        && !capture
                            .checkpoint(capture::Phase::Held, window, page.toolbar_density.metrics())
                            .expect("held toolbar capture acknowledgement")
                    {
                        return None;
                    }
                    println!("Aether startup toolbar: no Back/Forward/Reload from held-frame input");
                    page.input.as_ref().expect("same waiting stream")
                        .try_send(Control::Text(fixture::RELEASE)).expect("explicit frame release");
                    println!("Aether: stock IPC title normalized for chrome; native readback={}", !native.is_empty());
                    stage = Stage::WaitingForFrame;
                }
                Stage::WaitingForFrame if page.page_title == fixture::LIVE
                    && page.content_surface() == ContentSurface::Live =>
                {
                    assert!(page.frame.is_some() && page.history == STOCK_SHAPED_HISTORY);
                    let metrics = page.toolbar_density.metrics();
                    if windows_ci && !check_native_placement(
                        window, metrics.button, metrics.height, "ready", &mut blocked_placement,
                    ) {
                        return None;
                    }
                    let sender = page.input.as_ref().expect("same ready stream").clone();
                    let (address, web) = (page.address_focus.clone(), page.focus.clone());
                    let stops = toolbar_stops(window, cx, &address, &web).expect("ready toolbar Tab cycle");
                    assert_eq!(
                        Some(stops.len()),
                        held_stops.map(|held| held + 3),
                        "exactly the three navigation stops must reappear with the first frame"
                    );
                    // Navigation buttons precede the address field in the drawn
                    // toolbar. Reuse the actual forward Tab walk already made.
                    let [.., back, forward, reload, _] = stops.as_slice() else {
                        panic!("ready toolbar Tab cycle did not contain the navigation strip");
                    };
                    println!(
                        "Aether startup toolbar ready viewport={:?} scale={} visible={} active={} \
                         (logical viewport, not measured button bounds)",
                        window.viewport_size(), window.scale_factor(),
                        window.is_visible(), window.is_window_active(),
                    );
                    click_navigation_strip(window, cx, metrics.button, metrics.height, Some(PointerAudit {
                        sender: &sender,
                        tab_focus: [back.as_ref(), forward.as_ref(), reload.as_ref()],
                    }));
                    window.focus(&web, cx);
                    assert!(web.is_focused(window));
                    sender.try_send(Control::Text(fixture::BEGIN_SHORTCUTS))
                        .expect("ready pointer/shortcut FIFO boundary");
                    for key in ["ctrl-r", "f5", "alt-left", "alt-right"] {
                        history_press(window, cx, key, None);
                    }
                    sender.try_send(Control::Text(fixture::POST_AUDIT)).expect("ready FIFO audit");
                    stage = Stage::CheckingReady;
                }
                Stage::CheckingReady if page.page_title == fixture::POST_OK => {
                    if let Some(capture) = &mut capture {
                        assert!(page.content_surface() == ContentSurface::Live
                            && page.frame.is_some() && page.history == STOCK_SHAPED_HISTORY);
                        if !capture
                            .checkpoint(capture::Phase::Ready, window, page.toolbar_density.metrics())
                            .expect("ready toolbar capture acknowledgement")
                        {
                            return None;
                        }
                    }
                    println!("Aether startup toolbar: ready clicks and shortcuts reached the same binding");
                    entity.update(cx, |page, cx| {
                        drop(page.input.take());
                        cx.notify();
                    });
                    stage = Stage::Reaping;
                }
                _ => {}
            }
            None
        });
        match result {
            Ok(Some(passed)) => return passed,
            Ok(None) => {}
            Err(error) => {
                eprintln!("Own startup toolbar window update failed: {error}");
                return false;
            }
        }
    }
    if let Some((checkpoint, placement)) = blocked_placement {
        eprintln!(
            "Aether startup toolbar Windows CI blocked at {checkpoint} before input: {placement:?}"
        );
    }
    eprintln!("Native toolbar startup probe deadline: {stage:?}");
    false
}

#[cfg(test)]
mod placement_tests {
    use super::{NativePlacement, OsStr, expected_startup_motion, hosted_windows_fixture};

    #[test]
    fn startup_motion_requires_a_matching_pair_of_readable_windows_samples() {
        assert_eq!(
            expected_startup_motion(false, Some(true), Some(true)),
            Some(false)
        );
        assert_eq!(
            expected_startup_motion(false, Some(false), Some(false)),
            Some(true)
        );
        assert_eq!(
            expected_startup_motion(true, Some(true), Some(true)),
            Some(true)
        );
        assert_eq!(
            expected_startup_motion(true, Some(false), Some(false)),
            Some(true)
        );
        for (before, after) in [
            (None, None),
            (Some(true), None),
            (None, Some(false)),
            (Some(false), Some(true)),
            (Some(true), Some(false)),
        ] {
            assert_eq!(expected_startup_motion(false, before, after), None);
            assert_eq!(expected_startup_motion(true, before, after), None);
        }
    }

    #[test]
    fn visible_fixture_only_accepts_a_hosted_windows_job() {
        let actions = Some(OsStr::new("true"));
        let windows = Some(OsStr::new("Windows"));
        let hosted = Some(OsStr::new("github-hosted"));
        assert!(hosted_windows_fixture(true, actions, windows, hosted));
        assert!(!hosted_windows_fixture(false, actions, windows, hosted));
        assert!(!hosted_windows_fixture(true, None, windows, hosted));
        assert!(!hosted_windows_fixture(true, actions, None, hosted));
        assert!(!hosted_windows_fixture(true, actions, windows, None));
        assert!(!hosted_windows_fixture(
            true,
            actions,
            windows,
            Some(OsStr::new("self-hosted"))
        ));
    }

    #[test]
    fn visible_active_finite_viewport_covers_the_entire_strip() {
        let usable = NativePlacement {
            width: 840.,
            height: 480.,
            scale: 1.25,
            visible: true,
            active: true,
        };
        assert!(usable.covers_navigation_strip(36., 52.));
        for unusable in [
            NativePlacement {
                visible: false,
                ..usable
            },
            NativePlacement {
                active: false,
                ..usable
            },
            NativePlacement {
                width: i32::MIN as f32,
                ..usable
            },
            NativePlacement {
                height: f32::NAN,
                ..usable
            },
            NativePlacement {
                width: f32::INFINITY,
                ..usable
            },
            NativePlacement {
                width: 123.,
                ..usable
            },
            NativePlacement {
                height: 51.,
                ..usable
            },
            NativePlacement {
                scale: 0.,
                ..usable
            },
            NativePlacement {
                scale: f32::INFINITY,
                ..usable
            },
        ] {
            assert!(!unusable.covers_navigation_strip(36., 52.), "{unusable:?}");
        }
    }
}

#[cfg(test)]
mod fixture_args_tests {
    use super::{OsString, is_fixture_launch};

    #[test]
    fn child_matches_only_the_exact_stock_launch_arguments() {
        let accepts = |args: &[&str]| is_fixture_launch(args.iter().copied().map(OsString::from));
        assert!(accepts(&[
            "--stream",
            "--history-availability",
            "--page-scroll-keys"
        ]));
        assert!(!accepts(&["--stream", "--history-availability"]));
        assert!(!accepts(&[
            "--stream",
            "--page-scroll-keys",
            "--history-availability"
        ]));
        assert!(!accepts(&[
            "--stream",
            "--history-availability",
            "--unknown"
        ]));
        assert!(!accepts(&[
            "--stream",
            "--history-availability",
            "--page-scroll-keys",
            "--unknown"
        ]));
    }
}

#[cfg(all(windows, test))]
#[test]
fn motion_proof_requires_one_real_registration_quit_and_successful_revocation() {
    use toolbar::motion::Lifecycle;
    let registered = MotionProof::Awaiting.advance(Lifecycle::Registered);
    let quitting = registered.advance(Lifecycle::Quitting);
    assert_eq!(quitting.advance(Lifecycle::Revoked), MotionProof::Revoked);
    assert_eq!(registered.advance(Lifecycle::Revoked), MotionProof::Invalid);
    assert_eq!(
        registered.advance(Lifecycle::Registered),
        MotionProof::Invalid
    );
    assert_eq!(quitting.advance(Lifecycle::Failed), MotionProof::Invalid);
    assert_eq!(
        MotionProof::MustSkip.advance(Lifecycle::Registered),
        MotionProof::Invalid,
    );
    assert_eq!(
        MotionProof::MustSkip.advance(Lifecycle::NotObserved),
        MotionProof::NotObserved,
    );
    assert_eq!(
        MotionProof::Awaiting
            .advance(Lifecycle::NotObserved)
            .advance(Lifecycle::Registered),
        MotionProof::Invalid,
    );
}
