//! Manual native diagnostic for two simultaneous AE02 local surfaces.
//! It does not initialize the production browser, UA navigation or profiles.
#[path = "ae02_split_gpui_smoke/capture.rs"]
mod capture;
#[path = "ae02_split_gpui_smoke/transport.rs"]
mod transport;

use std::{
    cell::Cell,
    ffi::OsString,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    num::NonZeroU16,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use aether::theme::Theme;
use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{Binding, Registry, ViewId},
    split::{Axis, Split, VisibleLayout},
};
use gpui::{
    App, Bounds, ClickEvent, Context, FocusHandle, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Render, RenderImage, Role,
    ScrollDelta, ScrollEvent, TouchPhase, Window, WindowAppearance, WindowBounds, WindowOptions,
    div, point, prelude::*, px, rgb, size,
};
use render_bridge::{
    control::Control,
    split::{
        Change, Command, Event, Focus, FocusGate, FocusGeneration, Frame, FrameKey, Message,
        PageField, RequestId, RoutedInput, Slot, WebInput,
    },
};
use transport::{Client, HEIGHT, Notice, SESSION, Transport, WIDTH, index, surface};

const SLOTS: [Slot; 2] = [Slot::A, Slot::B];
const OPEN_A: RequestId = RequestId::new(1).unwrap();
const OPEN_B: RequestId = RequestId::new(2).unwrap();
const SET_SPLIT: RequestId = RequestId::new(3).unwrap();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LocalPage {
    Start,
    About,
}

impl LocalPage {
    fn path(self) -> &'static str {
        match self {
            Self::Start => "/",
            Self::About => "/about",
        }
    }

    fn from_wire(raw: &str) -> Option<(NonZeroU16, Self)> {
        // Only recognize labels for this host's two built-in documents. No
        // text derived from an event is ever passed to an address bar/loader.
        let (port, rest) = raw.strip_prefix("http://127.0.0.1:")?.split_once('/')?;
        if port.starts_with('0') || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let port = NonZeroU16::new(port.parse().ok()?)?;
        let page = match rest {
            "" => Self::Start,
            "about" => Self::About,
            _ => return None,
        };
        Some((port, page))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Hello,
    OpeningA { applied: bool },
    OpeningB,
    ApplyingSplit,
    Visible,
    Stopped,
}

struct PairState {
    phase: Phase,
    port: Option<NonZeroU16>,
    pages: [Option<LocalPage>; 2],
}

impl PairState {
    fn new() -> Self {
        Self {
            phase: Phase::Hello,
            port: None,
            pages: [None, None],
        }
    }

    fn hello(&mut self) -> io::Result<Command> {
        if self.phase != Phase::Hello {
            return Err(bad("unexpected second split handshake"));
        }
        self.phase = Phase::OpeningA { applied: false };
        Ok(Command::Change(OPEN_A, Change::Open(surface(Slot::A).view)))
    }

    fn accepts_slot(&self, slot: Slot) -> bool {
        match self.phase {
            Phase::Hello | Phase::Stopped => false,
            Phase::OpeningA { .. } => slot == Slot::A,
            Phase::OpeningB | Phase::ApplyingSplit | Phase::Visible => true,
        }
    }

    fn event(&mut self, event: Event) -> io::Result<Option<Command>> {
        match event {
            Event::Applied(request) => match (self.phase, request) {
                (Phase::OpeningA { applied: false }, OPEN_A) => {
                    self.phase = Phase::OpeningA { applied: true };
                }
                (Phase::OpeningB, OPEN_B) => {
                    self.phase = Phase::ApplyingSplit;
                    return Ok(Some(Command::Change(SET_SPLIT, Change::SetSplit(true))));
                }
                (Phase::ApplyingSplit, SET_SPLIT) => self.phase = Phase::Visible,
                _ => return Err(bad("unexpected split change receipt")),
            },
            Event::Rejected(_) => return Err(bad("the host rejected split setup")),
            Event::Page(page) => {
                let slot = page.view.slot;
                if !self.accepts_slot(slot) || page.view != surface(slot).view {
                    return Err(bad("AE02 page event does not match an opened view"));
                }
                if page.field == PageField::Url {
                    let (port, path) = LocalPage::from_wire(page.text())
                        .ok_or_else(|| bad("unexpected AE02 local page label"))?;
                    if self.port.is_some_and(|known| known != port)
                        || (self.port.is_none() && slot != Slot::A)
                        || (self.phase != Phase::Visible && path != LocalPage::Start)
                    {
                        return Err(bad("unexpected AE02 local origin or startup page"));
                    }
                    self.port = Some(port);
                    self.pages[index(slot)] = Some(path);
                }
            }
            Event::FocusConfirmed(_) | Event::FocusRejected(_) => {
                return Err(bad("focus was not part of split setup"));
            }
        }
        if self.phase == (Phase::OpeningA { applied: true })
            && self.pages[index(Slot::A)] == Some(LocalPage::Start)
        {
            self.phase = Phase::OpeningB;
            return Ok(Some(Command::Change(
                OPEN_B,
                Change::Open(surface(Slot::B).view),
            )));
        }
        Ok(None)
    }
}

fn bad(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

#[derive(Clone, Copy, Debug)]
struct FrameEvidence {
    signature: u64,
    painted: bool,
    about: bool,
    link: Option<(u32, u32)>,
}

impl FrameEvidence {
    fn sample(rgba: &[u8]) -> Self {
        // Only sampled in --check, using the fixed, verified local viewport.
        let stride = WIDTH as usize * 4;
        let painted = matches!(
            rgba.get(..4),
            Some([243, 243, 247, 255] | [247, 243, 243, 255])
        );
        let about_colors = [[232, 225, 250, 255], [250, 225, 232, 255]];
        let about_area = rgba.chunks_exact(stride).skip(28).take(52);
        let about = about_area
            .flat_map(|row| row[36 * 4..106 * 4].as_chunks::<4>().0)
            .filter(|pixel| about_colors.contains(pixel))
            .take(24)
            .count()
            == 24;
        let accent = [[105, 74, 176, 255], [176, 74, 105, 255]];
        let link = rgba
            .chunks_exact(stride)
            .enumerate()
            .skip(HEIGHT as usize / 2)
            .take(HEIGHT as usize / 2 - 12)
            .find_map(|(y, row)| {
                let mut span = 0;
                for x in 40..WIDTH as usize / 2 {
                    if accent.iter().any(|color| row[x * 4..x * 4 + 4] == *color) {
                        span += 1;
                        if span == 40 {
                            return Some(((x - span / 2) as u32, (y - 5) as u32));
                        }
                    } else {
                        span = 0;
                    }
                }
                None
            });
        let mut signature = DefaultHasher::new();
        rgba.hash(&mut signature);
        Self {
            signature: signature.finish(),
            painted,
            about,
            link,
        }
    }
}

struct PaneImage {
    key: FrameKey,
    image: Arc<RenderImage>,
    evidence: Option<FrameEvidence>,
}

struct Routes {
    browser: BrowserState,
    window: WindowId,
    registry: Registry,
    bindings: [Binding; 2],
    gate: FocusGate,
    request: Option<Focus>,
    displayed: Option<Focus>,
}

impl Routes {
    fn new() -> Self {
        let mut browser = BrowserState::default();
        let profile_id = ProfileId::new(1).unwrap();
        let workspace_id = WorkspaceId::new(1).unwrap();
        let window = WindowId::new(1).unwrap();
        let tabs = SLOTS.map(|slot| TabId::new(index(slot) as u64 + 1).unwrap());
        for command in [
            BrowserCommand::CreateProfile {
                id: profile_id,
                name: "AE02 diagnostic".into(),
            },
            BrowserCommand::CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Local".into(),
            },
            BrowserCommand::OpenWindow {
                id: window,
                profile_id,
                workspace_id,
            },
            BrowserCommand::OpenTab {
                id: tabs[0],
                window_id: window,
            },
            BrowserCommand::OpenTab {
                id: tabs[1],
                window_id: window,
            },
            BrowserCommand::SetSplit {
                window_id: window,
                split: Split::new(tabs, Axis::Horizontal, 50),
            },
            BrowserCommand::ActivateTab {
                window_id: window,
                tab_id: tabs[0],
            },
        ] {
            browser.dispatch(command).expect("fixed AE02 demo domain");
        }
        let mut registry = Registry::default();
        let bindings = tabs.map(|tab| {
            let view = ViewId::new(tab.get()).expect("fixed AE02 view id");
            registry
                .bind(&browser, window, tab, view)
                .expect("fixed local AE02 binding")
        });
        Self {
            browser,
            window,
            registry,
            bindings,
            gate: FocusGate::new(SESSION),
            request: None,
            displayed: None,
        }
    }

    fn layout(&self) -> Option<VisibleLayout> {
        self.browser.window(self.window)?.visible_layout()
    }

    fn report_window(&mut self, active: bool) -> io::Result<()> {
        if (self.browser.focused_window() == Some(self.window)) != active {
            self.browser
                .dispatch(BrowserCommand::ReportWindowFocus {
                    window_id: self.window,
                    focused: active,
                })
                .map_err(|_| bad("local model refused the native window activation"))?;
        }
        Ok(())
    }

    fn activate(&mut self, shown: Option<VisibleLayout>, slot: Slot) -> io::Result<bool> {
        let Some(shown) = shown.filter(|layout| Some(*layout) == self.layout()) else {
            return Ok(false);
        };
        if let Some(command) = shown.activation_command(&self.browser, self.window, index(slot)) {
            self.browser
                .dispatch(command)
                .map_err(|_| bad("local model refused the pane activation"))?;
        }
        Ok(self.matches(slot))
    }

    fn matches(&self, slot: Slot) -> bool {
        self.registry.matches_focused_pane(
            &self.browser,
            self.window,
            index(slot),
            self.bindings[index(slot)],
        )
    }

    fn update_focus(&mut self, slot: Option<Slot>) -> io::Result<Option<Command>> {
        let target = slot
            .filter(|&slot| self.matches(slot))
            .map(|slot| surface(slot).view);
        if self.request.and_then(|focus| focus.target) == target {
            return Ok(None);
        }
        let generation = self
            .request
            .map_or(Some(1), |focus| focus.generation.get().checked_add(1))
            .and_then(FocusGeneration::new)
            .ok_or_else(|| bad("local split focus generation exhausted"))?;
        let focus = Focus { generation, target };
        if !self.gate.request(Message {
            session: SESSION,
            body: focus,
        }) {
            return Err(bad("local split focus generation was not accepted"));
        }
        self.request = Some(focus);
        self.displayed = None;
        Ok(Some(Command::SetFocus(focus)))
    }

    fn focus_reply(&mut self, message: &Message<Event>) -> io::Result<()> {
        if self.gate.reply(message) {
            match message.body {
                Event::FocusConfirmed(focus) => self.displayed = Some(focus),
                Event::FocusRejected(_) => {
                    return Err(bad("the host rejected the current local focus"));
                }
                _ => return Err(bad("unexpected local focus receipt")),
            }
        }
        // A superseded focus reply cannot make an earlier target usable again.
        Ok(())
    }

    fn input(&self, slot: Slot, control: Control) -> Option<RoutedInput> {
        if !self.matches(slot) {
            return None;
        }
        let routed = RoutedInput {
            surface: surface(slot),
            focus: self.request?.generation,
            input: WebInput::new(control).ok()?,
        };
        self.gate.permits(SESSION, &routed).then_some(routed)
    }
}

struct SplitWindow {
    state: PairState,
    mode: RunMode,
    routes: Routes,
    hits: HitBoxes,
    focus: [FocusHandle; 2],
    armed: Option<(Slot, FocusGeneration)>,
    panes: [Option<PaneImage>; 2],
    link: Client,
    failed: Rc<Cell<bool>>,
}

impl SplitWindow {
    fn notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        if self.link.is_stopping() {
            return;
        }
        let result = match notice {
            Notice::Hello => self
                .state
                .hello()
                .and_then(|command| self.link.send(command)),
            Notice::Event(event)
                if self.state.phase == Phase::Visible
                    && matches!(
                        event.body,
                        Event::FocusConfirmed(_) | Event::FocusRejected(_)
                    ) =>
            {
                self.routes.focus_reply(&event)
            }
            Notice::Event(event) => self
                .state
                .event(event.body)
                .and_then(|command| command.map_or(Ok(()), |command| self.link.send(command))),
            Notice::Pixels(lease) => lease.transfer(|frame| self.install(frame, cx)),
        };
        self.failure(result, cx);
        cx.notify();
    }

    fn install(&mut self, frame: Frame, cx: &mut Context<Self>) -> io::Result<()> {
        let key = frame.key();
        let slot = key.tag.surface.view.slot;
        let pane = &mut self.panes[index(slot)];
        if !self.state.accepts_slot(slot)
            || pane
                .as_ref()
                .is_some_and(|previous| previous.key.tag.sequence >= key.tag.sequence)
        {
            return Err(bad("AE02 image doesn't advance its opened surface"));
        }
        let evidence = (self.mode == RunMode::Check).then(|| FrameEvidence::sample(frame.rgba()));
        let buffer = image::RgbaImage::from_raw(WIDTH, HEIGHT, frame.into_rgba())
            .ok_or_else(|| bad("invalid fixed AE02 pixels"))?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(old) = pane.replace(PaneImage {
            key,
            image,
            evidence,
        }) {
            cx.drop_image(old.image, None);
        }
        Ok(())
    }

    fn starting_pair_is_painted(&self) -> bool {
        self.state.phase == Phase::Visible
            && self.state.pages == [Some(LocalPage::Start), Some(LocalPage::Start)]
            && SLOTS.into_iter().all(|slot| {
                self.panes[index(slot)].as_ref().is_some_and(|pane| {
                    pane.key.tag.surface == surface(slot)
                        && pane
                            .evidence
                            .is_some_and(|evidence| evidence.painted && !evidence.about)
                })
            })
    }

    fn check_flags(&self, window: &Window) -> String {
        let start = self.state.pages.map(|page| page == Some(LocalPage::Start));
        let local = self.state.pages.map(|page| page.is_some());
        let present = SLOTS.map(|slot| self.panes[index(slot)].is_some());
        let exact = SLOTS.map(|slot| {
            self.panes[index(slot)].as_ref().is_some_and(|pane| {
                pane.key.session == SESSION && pane.key.tag.surface == surface(slot)
            })
        });
        let start_pixels = SLOTS.map(|slot| {
            self.panes[index(slot)].as_ref().is_some_and(|pane| {
                pane.evidence
                    .is_some_and(|frame| frame.painted && !frame.about)
            })
        });
        let tabs = SLOTS.map(|slot| self.hits.tabs[index(slot)].get().is_some());
        let views = SLOTS.map(|slot| self.hits.views[index(slot)].get().is_some());
        format!(
            "window_active={} host_phase={:?} local_urls={local:?} start_urls={start:?} \
             frames_present={present:?} frames_exact={exact:?} start_pixels={start_pixels:?} \
             chooser_geometry={tabs:?} viewport_geometry={views:?} stop_geometry={}",
            window.is_window_active(),
            self.state.phase,
            self.hits.stop.get().is_some()
        )
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        for image in self.panes.iter_mut().filter_map(Option::take) {
            cx.drop_image(image.image, None);
        }
        self.armed = None;
        self.routes.displayed = None;
        self.state.phase = Phase::Stopped;
        self.state.pages = [None, None];
        cx.notify();
    }
}

type BoundsCell = Rc<Cell<Option<Bounds<Pixels>>>>;

fn record_bounds(bounds: BoundsCell) -> impl IntoElement {
    gpui::canvas(move |rect, _, _| bounds.set(Some(rect)), |_, (), _, _| {})
        .absolute()
        .inset_0()
}

#[derive(Default)]
struct HitBoxes {
    tabs: [BoundsCell; 2],
    views: [BoundsCell; 2],
    stop: BoundsCell,
}

impl HitBoxes {
    fn viewport_point(&self, slot: Slot, value: Point<Pixels>) -> Option<(f32, f32)> {
        let rect = self.views[index(slot)].get()?;
        let offset = value - rect.origin;
        let (x, y) = (f32::from(offset.x), f32::from(offset.y));
        (rect.contains(&value)
            && (0.0..WIDTH as f32).contains(&x)
            && (0.0..HEIGHT as f32).contains(&y))
        .then_some((x, y))
    }
}

impl SplitWindow {
    fn panes_ready(&self) -> bool {
        self.state.phase == Phase::Visible
            && self.panes.iter().all(Option::is_some)
            && self.state.pages.iter().all(Option::is_some)
    }

    fn failure(&mut self, result: io::Result<()>, cx: &mut Context<Self>) {
        if let Err(error) = result
            && !self.link.is_stopping()
        {
            self.failed.set(true);
            eprintln!("AE02 split example: {error}");
            self.link.stop();
            self.clear(cx);
        }
    }

    fn sync_native_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.link.is_stopping() {
            return;
        }
        let result = (|| {
            self.routes.report_window(window.is_window_active())?;
            let target = SLOTS.into_iter().find(|&slot| {
                self.panes_ready()
                    && self.focus[index(slot)].is_focused(window)
                    && self.routes.matches(slot)
            });
            if let Some(command) = self.routes.update_focus(target)? {
                self.armed = None;
                self.link.send(command)?;
            }
            Ok(())
        })();
        self.failure(result, cx);
        cx.notify();
    }

    fn select(
        &mut self,
        slot: Slot,
        shown: Option<VisibleLayout>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.panes_ready() || self.link.is_stopping() || !window.is_window_active() {
            return;
        }
        let result = (|| {
            self.routes.report_window(true)?;
            if self.routes.activate(shown, slot)? {
                window.focus(&self.focus[index(slot)], cx);
                self.sync_native_focus(window, cx);
            }
            Ok(())
        })();
        self.failure(result, cx);
    }

    fn pointer(
        &self,
        slot: Slot,
        point: Point<Pixels>,
        kind: u8,
        amount: f32,
        window: &Window,
    ) -> Option<RoutedInput> {
        if self.link.is_stopping()
            || !self.panes_ready()
            || !window.is_window_active()
            || !self.focus[index(slot)].is_focused(window)
            || self.panes[index(slot)].as_ref()?.key.tag.surface != surface(slot)
        {
            return None;
        }
        let (x, y) = self.hits.viewport_point(slot, point)?;
        self.routes
            .input(slot, Control::Pointer(kind, x, y, amount))
    }

    fn content_down(
        &mut self,
        slot: Slot,
        snapshot: Option<VisibleLayout>,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.armed = None;
        if event.modifiers != Modifiers::default() || event.first_mouse {
            return;
        }
        if let Some(input) = self.pointer(slot, event.position, b'D', 0., window) {
            self.armed = Some((slot, input.focus));
        } else if self.hits.viewport_point(slot, event.position).is_some() {
            // The first click may select a pane, but is never replayed to it.
            self.select(slot, snapshot, window, cx);
        }
    }

    fn content_click(
        &mut self,
        slot: Slot,
        event: &ClickEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some((armed_slot, focus)) = self.armed.take() else {
            return;
        };
        let ClickEvent::Mouse(mouse) = event else {
            return;
        };
        if armed_slot != slot || mouse.up.modifiers != Modifiers::default() {
            return;
        }
        let (Some(movement), Some(down), Some(up)) = (
            self.pointer(slot, mouse.down.position, b'M', 0., window),
            self.pointer(slot, mouse.down.position, b'D', 0., window),
            self.pointer(slot, mouse.up.position, b'U', 0., window),
        ) else {
            return;
        };
        if [movement.focus, down.focus, up.focus] != [focus; 3] {
            return;
        }
        let result = self.link.click([movement, down, up]);
        self.failure(result, cx);
    }

    fn content_scroll(
        &mut self,
        slot: Slot,
        event: &ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if event.modifiers != Modifiers::default() {
            return;
        }
        let dy = f32::from(event.delta.pixel_delta(px(16.)).y);
        if dy == 0. {
            return;
        }
        if let Some(input) = self.pointer(slot, event.position, b'W', dy, window) {
            let result = self.link.send(Command::Input(input));
            self.failure(result, cx);
        }
    }
}

impl Render for SplitWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::System.palette(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let show = self.panes_ready();
        let snapshot = self.routes.layout();
        let status = match self.state.phase {
            Phase::Stopped if self.failed.get() => "Проверка прервана",
            Phase::Stopped => "Поток закрыт",
            _ if show => "Две локальные поверхности",
            _ => "Ожидаем две поверхности Servo",
        };
        div()
            .id("ae02-split-diagnostic")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(12.))
            .bg(rgb(colors.window))
            .text_color(rgb(colors.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().id("ae02-status").role(Role::Status).child(status))
                    .child(
                        div()
                            .id("ae02-stop")
                            .relative()
                            .role(Role::Button)
                            .aria_label("Остановить локальный host")
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(11.))
                            .bg(rgb(colors.surface))
                            .on_click(cx.listener(|page, _, _, _| page.link.stop()))
                            .child("Остановить host")
                            .child(record_bounds(self.hits.stop.clone())),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .children(SLOTS.into_iter().map(|slot| {
                        let i = index(slot);
                        let (card, choose, viewport, label) = match slot {
                            Slot::A => (
                                "ae02-pane-a",
                                "ae02-choose-a",
                                "ae02-viewport-a",
                                "Панель A",
                            ),
                            Slot::B => (
                                "ae02-pane-b",
                                "ae02-choose-b",
                                "ae02-viewport-b",
                                "Панель B",
                            ),
                        };
                        let path = self.state.pages[i].map_or("—", LocalPage::path);
                        let chosen = self.routes.matches(slot) && self.focus[i].is_focused(window);
                        let confirmed = chosen
                            && self
                                .routes
                                .displayed
                                .is_some_and(|focus| focus.target == Some(surface(slot).view));
                        let focus_text = if confirmed {
                            " · ввод готов"
                        } else if chosen {
                            " · ждём фокус"
                        } else {
                            ""
                        };
                        div()
                            .id(card)
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .p(px(6.))
                            .rounded(px(11.))
                            .border_1()
                            .border_color(rgb(colors.border))
                            .bg(rgb(colors.surface))
                            .child(
                                div()
                                    .id(choose)
                                    .role(Role::Button)
                                    .aria_label(format!("Выбрать {label}"))
                                    .relative()
                                    .px(px(6.))
                                    .py(px(4.))
                                    .rounded(px(10.))
                                    .bg(rgb(if confirmed {
                                        colors.active
                                    } else {
                                        colors.surface
                                    }))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.select(slot, snapshot, window, cx)
                                    }))
                                    .child(format!("{label} · {path}{focus_text}"))
                                    .child(record_bounds(self.hits.tabs[i].clone())),
                            )
                            .child(
                                div()
                                    .id(viewport)
                                    .role(Role::WebView)
                                    .aria_label(label)
                                    .relative()
                                    .track_focus(&self.focus[i])
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |view, event, window, cx| {
                                            view.content_down(slot, snapshot, event, window, cx);
                                        }),
                                    )
                                    .on_click(cx.listener(move |view, event, window, cx| {
                                        view.content_click(slot, event, window, cx);
                                    }))
                                    .on_scroll(cx.listener(move |view, event, window, cx| {
                                        view.content_scroll(slot, event, window, cx);
                                    }))
                                    .w(px(WIDTH as f32))
                                    .h(px(HEIGHT as f32))
                                    .overflow_hidden()
                                    .rounded(px(10.))
                                    .when_some(
                                        self.panes[i].as_ref().filter(|_| show),
                                        |pane, frame| {
                                            pane.child(gpui::img(frame.image.clone()).size_full())
                                        },
                                    )
                                    .child(record_bounds(self.hits.views[i].clone())),
                            )
                    })),
            )
    }
}

const CHECK_PASSED: &str = "Aether AE02 GPUI check passed";
const CHECK_LIMIT: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RunMode {
    Manual,
    Check,
}

fn options(mut args: impl Iterator<Item = OsString>) -> io::Result<(RunMode, PathBuf)> {
    let usage =
        || bad("usage: ae02_split_gpui_smoke [--check] <trusted built --features split-v2 host>");
    let first = args.next().ok_or_else(usage)?;
    let (mode, path) = if first == "--check" {
        (
            RunMode::Check,
            PathBuf::from(args.next().ok_or_else(usage)?),
        )
    } else {
        (RunMode::Manual, PathBuf::from(first))
    };
    if args.next().is_some() {
        return Err(usage());
    }
    Ok((mode, path))
}

#[derive(Clone, Copy)]
enum CheckStage {
    Pair,
    FocusA,
    LinkAfterScroll {
        sequence: u64,
    },
    About,
    FocusB,
    Capture,
    ScrollB {
        a_pixels: u64,
        b_pixels: u64,
        b_sequence: u64,
    },
    Eof,
}

impl CheckStage {
    fn label(self) -> &'static str {
        match self {
            Self::Pair => "Pair",
            Self::FocusA => "FocusA",
            Self::LinkAfterScroll { .. } => "LinkAfterScroll",
            Self::About => "About",
            Self::FocusB => "FocusB",
            Self::ScrollB { .. } => "ScrollB",
            Self::Capture => "Capture",
            Self::Eof => "Eof",
        }
    }
}

enum CheckAction {
    Click(Point<Pixels>),
    Scroll(Point<Pixels>),
}

struct Check {
    page: gpui::Entity<SplitWindow>,
    deadline: Instant,
    stage: CheckStage,
    passed: Rc<Cell<bool>>,
    capture: Option<capture::Capture>,
}

impl Check {
    fn schedule(self, window: &Window) {
        window.on_next_frame(move |window, cx| self.advance(window, cx));
    }

    fn advance(mut self, window: &mut Window, cx: &mut App) {
        let page = self.page.read(cx);
        if matches!(self.stage, CheckStage::Eof)
            && page.state.phase == Phase::Stopped
            && page.panes.iter().all(Option::is_none)
            && !page.failed.get()
        {
            println!("Aether AE02 GPUI check: EOF cleared both images");
            self.passed.set(true);
            window.remove_window();
            return;
        }
        if page.state.phase == Phase::Stopped || page.failed.get() {
            eprintln!(
                "AE02 GPUI check lost the own local host at {}: {}",
                self.stage.label(),
                page.check_flags(window)
            );
            window.remove_window();
            return;
        }
        if !matches!(self.stage, CheckStage::Capture) && Instant::now() >= self.deadline {
            eprintln!(
                "AE02 GPUI check timed out at {}: {}",
                self.stage.label(),
                page.check_flags(window)
            );
            window.remove_window();
            return;
        }
        let action = self.next_action(page, window);
        match action {
            Ok(Some(action)) => dispatch(window, cx, action),
            Ok(None) => {}
            Err(error) => {
                eprintln!("AE02 GPUI check: {error}");
                window.remove_window();
                return;
            }
        }
        window.refresh();
        self.schedule(window);
    }

    fn next_action(
        &mut self,
        page: &SplitWindow,
        window: &Window,
    ) -> io::Result<Option<CheckAction>> {
        let paths = page.state.pages;
        let [a, b] = SLOTS.map(|slot| {
            let item = page.panes[index(slot)].as_ref()?;
            Some((item.key.tag.sequence.get(), item.evidence?))
        });
        let eligible = |slot: Slot| {
            page.hits.views[index(slot)].get().is_some_and(|view| {
                page.pointer(slot, view.center(), b'M', 0., window)
                    .is_some()
            })
        };
        let within = |slot: Slot, x: u32, y: u32| {
            page.hits.views[index(slot)]
                .get()
                .map(|view| view.origin + point(px(x as f32), px(y as f32)))
        };
        match self.stage {
            CheckStage::Pair if window.is_window_active() && page.starting_pair_is_painted() => {
                if let Some(tab) = page.hits.tabs[0].get() {
                    println!(
                        "Aether AE02 GPUI check: attached live A/B start images to the diagnostic window"
                    );
                    self.stage = CheckStage::FocusA;
                    return Ok(Some(CheckAction::Click(tab.center())));
                }
            }
            CheckStage::FocusA if eligible(Slot::A) => {
                let Some((sequence, pixels)) = a else {
                    return Ok(None);
                };
                if let Some((x, y)) = pixels.link {
                    if let Some(link) = within(Slot::A, x, y) {
                        self.stage = CheckStage::About;
                        return Ok(Some(CheckAction::Click(link)));
                    }
                } else if let Some(scroll) = within(Slot::A, 75, 125) {
                    self.stage = CheckStage::LinkAfterScroll { sequence };
                    return Ok(Some(CheckAction::Scroll(scroll)));
                }
            }
            CheckStage::LinkAfterScroll { sequence } if eligible(Slot::A) => {
                if let Some((newer, pixels)) = a
                    && newer > sequence
                    && let Some((x, y)) = pixels.link
                    && let Some(link) = within(Slot::A, x, y)
                {
                    self.stage = CheckStage::About;
                    return Ok(Some(CheckAction::Click(link)));
                }
            }
            CheckStage::About => {
                if paths[1] != Some(LocalPage::Start) {
                    return Err(bad("click in A changed B's local page"));
                }
                if paths[0] == Some(LocalPage::About)
                    && a.is_some_and(|(_, p)| p.painted && p.about)
                    && b.is_some_and(|(_, p)| p.painted && !p.about)
                    && let Some(tab) = page.hits.tabs[1].get()
                {
                    println!(
                        "Aether AE02 GPUI check: routed A's local click to /about; B stayed on /"
                    );
                    self.stage = CheckStage::FocusB;
                    return Ok(Some(CheckAction::Click(tab.center())));
                }
            }
            CheckStage::FocusB | CheckStage::ScrollB { .. } => {
                if paths != [Some(LocalPage::About), Some(LocalPage::Start)] {
                    return Err(bad("selecting or scrolling B changed a local page"));
                }
                if let (Some((_, a)), Some((now, b))) = (a, b)
                    && eligible(Slot::B)
                {
                    match self.stage {
                        CheckStage::FocusB if a.about && !b.about => {
                            if let Some(scroll) = within(Slot::B, 75, 125) {
                                if let Some(capture) = self.capture.as_mut() {
                                    capture.before_scroll(page);
                                }
                                self.stage = CheckStage::ScrollB {
                                    a_pixels: a.signature,
                                    b_pixels: b.signature,
                                    b_sequence: now,
                                };
                                return Ok(Some(CheckAction::Scroll(scroll)));
                            }
                        }
                        CheckStage::ScrollB {
                            a_pixels,
                            b_pixels,
                            b_sequence,
                        } => {
                            if a.signature != a_pixels {
                                return Err(bad("B's scroll changed A's image"));
                            }
                            if now > b_sequence
                                && b.signature != b_pixels
                                && b.painted
                                && !b.about
                                && a.about
                                && let Some(stop) = page.hits.stop.get()
                            {
                                println!(
                                    "Aether AE02 GPUI check: B scrolled after its focus receipt; A's /about frame stayed unchanged"
                                );
                                if let Some(capture) = self.capture.as_mut() {
                                    capture.publish(page, window)?;
                                    self.stage = CheckStage::Capture;
                                } else {
                                    self.stage = CheckStage::Eof;
                                    return Ok(Some(CheckAction::Click(stop.center())));
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            CheckStage::Capture => {
                let capture = self.capture.as_ref().expect("armed AE02 capture");
                if let Some(elapsed) = capture.acknowledged(page, window)? {
                    let stop = page
                        .hits
                        .stop
                        .get()
                        .ok_or_else(|| bad("missing AE02 stop control after capture"))?;
                    // The original behavior deadline excludes only the bounded evidence wait.
                    self.deadline += elapsed;
                    self.stage = CheckStage::Eof;
                    return Ok(Some(CheckAction::Click(stop.center())));
                }
            }
            _ => {}
        }
        Ok(None)
    }
}

fn dispatch(window: &mut Window, cx: &mut App, action: CheckAction) {
    // Programmatic GPUI PlatformInput in the owned native window, not hardware
    // input. It enters the same hit-testing, focus and WebInput handlers.
    match action {
        CheckAction::Click(position) => {
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position,
                    button: MouseButton::Left,
                    click_count: 1,
                    ..Default::default()
                }),
                cx,
            );
        }
        CheckAction::Scroll(position) => {
            window.dispatch_event(
                PlatformInput::Scroll(ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(-420.))),
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                }),
                cx,
            );
        }
    }
}

fn main() -> io::Result<()> {
    let (mode, path) = options(std::env::args_os().skip(1))?;
    let evidence = capture::Capture::from_ci(mode)?;
    let checked = Rc::new(Cell::new(false));
    let Transport {
        client,
        notices,
        joined,
    } = Transport::launch(&path, mode)?;
    let shutdown = client.clone();
    let failed = Rc::new(Cell::new(false));
    let app_failed = failed.clone();
    let app_checked = checked.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        let on_close = client.clone();
        cx.on_window_closed(move |cx, _| {
            if cx.windows().is_empty() {
                on_close.stop();
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(736.), px(320.)), cx)),
            is_resizable: false,
            ..WindowOptions::default()
        };
        let open_failed = app_failed.clone();
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Aether • AE02 local split");
            let page = cx.new(|cx: &mut Context<SplitWindow>| {
                let focus = SLOTS.map(|_| cx.focus_handle());
                cx.observe_window_activation(window, SplitWindow::sync_native_focus)
                    .detach();
                for handle in &focus {
                    cx.on_focus(handle, window, SplitWindow::sync_native_focus)
                        .detach();
                    cx.on_blur(handle, window, SplitWindow::sync_native_focus)
                        .detach();
                }
                cx.spawn(async move |entity, cx| {
                    while let Ok(notice) = notices.recv().await {
                        if entity
                            .update(cx, |page: &mut SplitWindow, cx| page.notice(notice, cx))
                            .is_err()
                        {
                            return;
                        }
                    }
                    let _ = entity.update(cx, |page, cx| page.clear(cx));
                })
                .detach();
                SplitWindow {
                    state: PairState::new(),
                    mode,
                    routes: Routes::new(),
                    focus,
                    hits: HitBoxes::default(),
                    armed: None,
                    panes: [None, None],
                    link: client,
                    failed: app_failed,
                }
            });
            if mode == RunMode::Check {
                Check {
                    page: page.clone(),
                    deadline: Instant::now() + CHECK_LIMIT,
                    stage: CheckStage::Pair,
                    passed: app_checked,
                    capture: evidence,
                }
                .schedule(window);
            }
            page
        });
        cx.spawn(async move |cx| match open.await {
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                open_failed.set(true);
                eprintln!("Opening AE02 split diagnostic failed: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    shutdown.stop();
    joined
        .join()
        .map_err(|_| io::Error::other("AE02 host monitor stopped unexpectedly"))??;
    if failed.get() {
        return Err(io::Error::other(
            "the local split diagnostic stopped with an error",
        ));
    }
    if mode == RunMode::Check {
        if !checked.get() {
            return Err(io::Error::other(
                "the AE02 GPUI route and EOF were not verified",
            ));
        }
        println!("{CHECK_PASSED}");
    } else {
        println!("Aether AE02: owned local host reaped after closing the stream");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_bridge::split::PageEvent;

    fn start_url(slot: Slot, port: u16) -> Event {
        Event::Page(
            PageEvent::new(
                surface(slot).view,
                PageField::Url,
                format!("http://127.0.0.1:{port}/"),
            )
            .unwrap(),
        )
    }

    #[test]
    fn failure_stage_name_does_not_include_sample_signatures() {
        let stage = CheckStage::ScrollB {
            a_pixels: u64::MAX,
            b_pixels: 42,
            b_sequence: 123,
        };
        assert_eq!(stage.label(), "ScrollB");
        assert_eq!(
            CheckStage::LinkAfterScroll { sequence: 99 }.label(),
            "LinkAfterScroll"
        );
    }

    #[test]
    fn native_check_requires_the_explicit_feature_host() {
        let parse = |args: &[&str]| options(args.iter().map(OsString::from));
        assert_eq!(
            parse(&["local host"]).unwrap(),
            (RunMode::Manual, PathBuf::from("local host"))
        );
        assert_eq!(
            parse(&["--check", "local host"]).unwrap(),
            (RunMode::Check, PathBuf::from("local host"))
        );
        assert!(parse(&["--check"]).is_err());
        assert!(parse(&["--check", "host", "else"]).is_err());
    }

    #[test]
    fn only_exact_focus_for_the_current_core_pane_routes_input() {
        let mut routes = Routes::new();
        let pointer = || Control::Pointer(b'D', 75., 125., 0.);
        routes.report_window(true).unwrap();
        let Some(Command::SetFocus(a)) = routes.update_focus(Some(Slot::A)).unwrap() else {
            panic!("expected A focus request");
        };
        assert_eq!(a.target, Some(surface(Slot::A).view));
        assert!(routes.input(Slot::A, pointer()).is_none());
        let reply = |focus| Message {
            session: SESSION,
            body: Event::FocusConfirmed(focus),
        };
        let wrong = Focus {
            target: Some(surface(Slot::B).view),
            ..a
        };
        routes.focus_reply(&reply(wrong)).unwrap();
        assert!(routes.input(Slot::A, pointer()).is_none());
        routes.focus_reply(&reply(a)).unwrap();
        assert_eq!(
            routes.input(Slot::A, pointer()).unwrap().surface,
            surface(Slot::A)
        );
        let layout = routes.layout();
        assert!(routes.activate(layout, Slot::B).unwrap());
        let Some(Command::SetFocus(b)) = routes.update_focus(Some(Slot::B)).unwrap() else {
            panic!("expected a new generation for B");
        };
        assert!(b.generation > a.generation);
        assert!(routes.input(Slot::B, pointer()).is_none());
        routes.focus_reply(&reply(a)).unwrap();
        assert!(routes.input(Slot::A, pointer()).is_none());
        assert!(routes.input(Slot::B, pointer()).is_none());
        routes.focus_reply(&reply(b)).unwrap();
        assert_eq!(
            routes.input(Slot::B, pointer()).unwrap().surface,
            surface(Slot::B)
        );
        routes.report_window(false).unwrap();
        assert!(routes.input(Slot::B, pointer()).is_none());
    }

    #[test]
    fn separate_start_link_and_about_pixel_evidence() {
        let start = [243, 243, 247, 255];
        let stride = WIDTH as usize * 4;
        let mut pixels = start.repeat(WIDTH as usize * HEIGHT as usize);
        let empty = FrameEvidence::sample(&pixels);
        assert!(empty.painted && !empty.about && empty.link.is_none());
        for pixel in pixels[100 * stride + 40 * 4..100 * stride + 80 * 4]
            .as_chunks_mut::<4>()
            .0
        {
            pixel.copy_from_slice(&[105, 74, 176, 255]);
        }
        let start_link = FrameEvidence::sample(&pixels);
        assert_eq!(start_link.link, Some((59, 95)));
        assert_ne!(start_link.signature, empty.signature);
        for pixel in pixels[32 * stride + 40 * 4..32 * stride + 64 * 4]
            .as_chunks_mut::<4>()
            .0
        {
            pixel.copy_from_slice(&[232, 225, 250, 255]);
        }
        let about = FrameEvidence::sample(&pixels);
        assert!(about.painted && about.about);
        assert_ne!(about.signature, start_link.signature);
    }

    #[test]
    fn only_a_confirmed_local_start_can_open_the_second_surface() {
        for url_first in [true, false] {
            let mut state = PairState::new();
            assert_eq!(
                state.hello().unwrap(),
                Command::Change(OPEN_A, Change::Open(surface(Slot::A).view))
            );
            let url = start_url(Slot::A, 43210);
            let accepted = Event::Applied(OPEN_A);
            let [first, second] = if url_first {
                [url, accepted]
            } else {
                [accepted, url]
            };
            assert_eq!(state.event(first).unwrap(), None);
            assert_eq!(
                state.event(second).unwrap(),
                Some(Command::Change(OPEN_B, Change::Open(surface(Slot::B).view)))
            );
            assert_eq!(
                state.event(Event::Applied(OPEN_B)).unwrap(),
                Some(Command::Change(SET_SPLIT, Change::SetSplit(true)))
            );
            assert_eq!(state.event(start_url(Slot::B, 43210)).unwrap(), None);
            assert_eq!(state.event(Event::Applied(SET_SPLIT)).unwrap(), None);
            assert_eq!(state.phase, Phase::Visible);
        }
    }

    #[test]
    fn no_other_origin_stale_receipt_or_unopened_view_advances_setup() {
        let mut state = PairState::new();
        state.hello().unwrap();
        assert!(state.event(start_url(Slot::B, 43210)).is_err());
        assert!(state.event(Event::Applied(SET_SPLIT)).is_err());
        assert!(state.event(start_url(Slot::A, 0)).is_err());
        state.event(start_url(Slot::A, 43210)).unwrap();
        state.event(Event::Applied(OPEN_A)).unwrap();
        assert!(state.event(start_url(Slot::B, 43211)).is_err());
        assert_eq!(state.pages, [Some(LocalPage::Start), None]);
    }
}
