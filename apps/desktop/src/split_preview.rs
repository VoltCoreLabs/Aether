//! The stock content child for the explicit, fixed 1x local AE02 preview.
#[cfg(debug_assertions)]
#[path = "split_preview/hosted_proof.rs"]
mod hosted_proof;
#[cfg(debug_assertions)]
#[path = "split_preview/proof_frame.rs"]
mod proof_frame;
#[path = "engine_session/split_launch.rs"]
mod split_launch;
#[path = "engine_session/split_session.rs"]
mod split_session;

use gpui::{
    Bounds, ClickEvent, Context, FocusHandle, Modifiers, MouseButton, MouseDownEvent, Pixels,
    Point, Render, RenderImage, Role, Window, div, prelude::*, px, rgb,
};
use render_bridge::{
    control::Control,
    split::{
        Change, Command, Event, Focus, FocusGate, FocusGeneration, Frame, FrameKey, Message,
        PageField, RequestId, RoutedInput, SessionId, Slot, WebInput,
    },
};
use split_session::{Client, HEIGHT, Notice, Shutdown, SplitSession, WIDTH, index, surface};
use std::{
    cell::Cell,
    io,
    num::NonZeroU16,
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::JoinHandle,
};

const SLOTS: [Slot; 2] = [Slot::A, Slot::B];
const OPEN_A: RequestId = RequestId::new(1).unwrap();
const OPEN_B: RequestId = RequestId::new(2).unwrap();
const SPLIT: RequestId = RequestId::new(3).unwrap();
static SESSION_IDS: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
struct Lifetime {
    closing: Cell<bool>,
    failed: Cell<bool>,
    #[cfg(debug_assertions)]
    proof_complete: Cell<bool>,
    #[cfg(debug_assertions)]
    proof_wheel_queued: Cell<Option<bool>>,
}

#[derive(Clone)]
pub(super) struct Stop {
    client: Client,
    life: Rc<Lifetime>,
}

impl Stop {
    pub(super) fn close(&self) {
        self.life.closing.set(true);
        self.client.stop();
    }

    pub(super) fn fail(&self) {
        self.life.failed.set(true);
        self.client.stop();
    }
}

pub(super) struct Owner {
    pub(super) stop: Stop,
    joined: JoinHandle<Shutdown>,
    #[cfg(debug_assertions)]
    proof_session: Option<SessionId>,
}

impl Owner {
    pub(super) fn finish(self) -> io::Result<()> {
        self.stop.close();
        self.joined
            .join()
            .map_err(|_| io::Error::other("AE02 preview worker stopped unexpectedly"))?
            .into_result()?;
        if self.stop.life.failed.get() {
            #[cfg(debug_assertions)]
            if let Some(session) = self.proof_session {
                println!(
                    "Aether stock AE02 failure cleanup Reaped pid={} session={}",
                    std::process::id(),
                    session.get()
                );
            }
            return Err(io::Error::other("the local AE02 preview failed"));
        }
        #[cfg(debug_assertions)]
        if let Some(session) = self.proof_session {
            if !self.stop.life.proof_complete.get() {
                return Err(io::Error::other("owned stock AE02 proof did not finish"));
            }
            println!(
                "Aether stock AE02 Reaped pid={} session={}",
                std::process::id(),
                session.get()
            );
        }
        Ok(())
    }
}

pub(super) struct Launch {
    session: SessionId,
    stop: Stop,
    notices: async_channel::Receiver<Notice>,
    #[cfg(debug_assertions)]
    proof: Option<hosted_proof::Proof>,
}

pub(super) fn launch(path: &Path) -> io::Result<(Launch, Owner)> {
    #[cfg(debug_assertions)]
    let proof = hosted_proof::Proof::from_environment()?;
    let session = SESSION_IDS
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .ok()
        .and_then(SessionId::new)
        .ok_or_else(|| io::Error::other("AE02 preview session identity exhausted"))?;
    let SplitSession {
        client,
        notices,
        joined,
    } = split_launch::launch(path, "light", session)?;
    let stop = Stop {
        client,
        life: Rc::default(),
    };
    Ok((
        Launch {
            session,
            stop: stop.clone(),
            notices,
            #[cfg(debug_assertions)]
            proof: proof.clone(),
        },
        Owner {
            stop,
            joined,
            #[cfg(debug_assertions)]
            proof_session: proof.map(|_| session),
        },
    ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Hello,
    OpeningA { applied: bool },
    OpeningB,
    Enabling,
    Visible,
    Stopped,
}

fn bad(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum LocalPage {
    Start,
    About,
}

fn local_page(raw: &str) -> Option<(NonZeroU16, LocalPage)> {
    let (port, route) = raw.strip_prefix("http://127.0.0.1:")?.split_once('/')?;
    if port.starts_with('0') || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port = NonZeroU16::new(port.parse().ok()?)?;
    match route {
        "" => Some((port, LocalPage::Start)),
        "about" => Some((port, LocalPage::About)),
        _ => None,
    }
}

struct Routes {
    session: SessionId,
    phase: Phase,
    port: Option<NonZeroU16>,
    pages: [Option<LocalPage>; 2],
    gate: FocusGate,
    focus: Option<Focus>,
}

impl Routes {
    fn new(session: SessionId) -> Self {
        Self {
            session,
            phase: Phase::Hello,
            port: None,
            pages: [None; 2],
            gate: FocusGate::new(session),
            focus: None,
        }
    }

    fn hello(&mut self) -> io::Result<Command> {
        if self.phase != Phase::Hello {
            return Err(bad("unexpected repeated AE02 preview hello"));
        }
        self.phase = Phase::OpeningA { applied: false };
        Ok(Command::Change(OPEN_A, Change::Open(surface(Slot::A).view)))
    }

    fn accepts(&self, slot: Slot) -> bool {
        match self.phase {
            Phase::Hello | Phase::Stopped => false,
            Phase::OpeningA { .. } => slot == Slot::A,
            _ => true,
        }
    }

    fn event(&mut self, message: Message<Event>) -> io::Result<Option<Command>> {
        if message.session != self.session {
            return Err(bad("AE02 preview notice belongs to a different session"));
        }
        match &message.body {
            Event::Applied(id) => match (self.phase, *id) {
                (Phase::OpeningA { applied: false }, OPEN_A) => {
                    self.phase = Phase::OpeningA { applied: true };
                }
                (Phase::OpeningB, OPEN_B) => {
                    self.phase = Phase::Enabling;
                    return Ok(Some(Command::Change(SPLIT, Change::SetSplit(true))));
                }
                (Phase::Enabling, SPLIT) => self.phase = Phase::Visible,
                _ => return Err(bad("unexpected AE02 preview setup receipt")),
            },
            Event::Rejected(_) => return Err(bad("AE02 preview setup was refused")),
            Event::FocusConfirmed(_) | Event::FocusRejected(_) if self.phase == Phase::Visible => {
                if self.gate.reply(&message) && matches!(message.body, Event::FocusRejected(_)) {
                    return Err(bad("AE02 preview focus was refused"));
                }
            }
            Event::FocusConfirmed(_) | Event::FocusRejected(_) => {
                return Err(bad("unexpected AE02 preview focus before split"));
            }
            Event::Page(page) => {
                let slot = page.view.slot;
                if !self.accepts(slot) || page.view != surface(slot).view {
                    return Err(bad("AE02 preview page does not match its fixed view"));
                }
                if page.field == PageField::Url {
                    let (port, page) = local_page(page.text())
                        .ok_or_else(|| bad("unexpected AE02 preview local page"))?;
                    if self.port.is_some_and(|known| known != port)
                        || self.port.is_none() && slot != Slot::A
                        || self.phase != Phase::Visible && page != LocalPage::Start
                    {
                        return Err(bad("unexpected AE02 preview local origin or startup page"));
                    }
                    self.port = Some(port);
                    self.pages[index(slot)] = Some(page);
                }
            }
        }
        if self.phase == (Phase::OpeningA { applied: true })
            && self.pages[0] == Some(LocalPage::Start)
        {
            self.phase = Phase::OpeningB;
            return Ok(Some(Command::Change(
                OPEN_B,
                Change::Open(surface(Slot::B).view),
            )));
        }
        Ok(None)
    }

    fn focus(&mut self, slot: Option<Slot>) -> io::Result<Option<Command>> {
        if self.phase != Phase::Visible {
            return Ok(None);
        }
        let target = slot.map(|slot| surface(slot).view);
        if self.focus.and_then(|focus| focus.target) == target {
            return Ok(None);
        }
        let generation = self
            .focus
            .map_or(Some(1), |focus| focus.generation.get().checked_add(1))
            .and_then(FocusGeneration::new)
            .ok_or_else(|| bad("AE02 preview focus identity exhausted"))?;
        let focus = Focus { generation, target };
        if !self.gate.request(Message {
            session: self.session,
            body: focus,
        }) {
            return Err(bad("AE02 preview focus generation was not accepted"));
        }
        self.focus = Some(focus);
        Ok(Some(Command::SetFocus(focus)))
    }

    fn input(&self, slot: Slot, control: Control) -> Option<RoutedInput> {
        let input = RoutedInput {
            surface: surface(slot),
            focus: self.focus?.generation,
            input: WebInput::new(control).ok()?,
        };
        (self.phase == Phase::Visible && self.gate.permits(self.session, &input)).then_some(input)
    }

    fn accepts_frame(&self, key: FrameKey, previous: Option<FrameKey>) -> bool {
        let slot = key.tag.surface.view.slot;
        key.session == self.session
            && self.accepts(slot)
            && key.tag.surface == surface(slot)
            && previous.is_none_or(|previous| previous.tag.sequence < key.tag.sequence)
    }
}

struct Pane {
    key: FrameKey,
    image: Arc<RenderImage>,
}

fn into_gpui_bgra(mut rgba: Vec<u8>) -> Vec<u8> {
    // AE02 transports RGBA; RenderImage stores BGRA without converting it.
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    rgba
}

type HitBox = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(super) struct Preview {
    routes: Routes,
    stop: Stop,
    focus: [FocusHandle; 2],
    bounds: [HitBox; 2],
    panes: [Option<Pane>; 2],
    armed: Option<(Slot, FocusGeneration)>,
}

impl Preview {
    pub(super) fn new(launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Launch {
            session,
            stop,
            notices,
            #[cfg(debug_assertions)]
            proof,
        } = launch;
        #[cfg(debug_assertions)]
        if let Some(proof) = proof {
            proof.schedule(cx.weak_entity(), window);
        }
        let focus = SLOTS.map(|_| cx.focus_handle().tab_stop(true));
        cx.observe_window_activation(window, Self::sync_focus)
            .detach();
        for handle in &focus {
            cx.on_focus(handle, window, Self::sync_focus).detach();
            cx.on_blur(handle, window, Self::sync_focus).detach();
        }
        cx.spawn(async move |entity, cx| {
            while let Ok(notice) = notices.recv().await {
                if entity
                    .update(cx, |this, cx| this.notice(notice, cx))
                    .is_err()
                {
                    return;
                }
            }
            let _ = entity.update(cx, |this, cx| {
                if !this.stop.life.closing.get() {
                    this.stop.fail();
                }
                this.clear(cx);
            });
        })
        .detach();
        Self {
            routes: Routes::new(session),
            stop,
            focus,
            bounds: SLOTS.map(|_| Rc::default()),
            panes: [None, None],
            armed: None,
        }
    }

    fn ready(&self) -> bool {
        self.routes.phase == Phase::Visible
            && self.routes.pages.iter().all(Option::is_some)
            && self.panes.iter().all(Option::is_some)
    }

    fn notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        if self.stop.client.is_stopping() {
            return;
        }
        let result = match notice {
            Notice::Hello => self
                .routes
                .hello()
                .and_then(|command| self.stop.client.send(command)),
            Notice::Event(message) => self.routes.event(message).and_then(|command| {
                command.map_or(Ok(()), |command| self.stop.client.send(command))
            }),
            Notice::Pixels(lease) => lease.transfer(|frame| self.install(frame, cx)),
        };
        self.handle(result, cx);
        cx.notify();
    }

    fn install(&mut self, frame: Frame, cx: &mut Context<Self>) -> io::Result<()> {
        let key = frame.key();
        let pane = &mut self.panes[index(key.tag.surface.view.slot)];
        if !self
            .routes
            .accepts_frame(key, pane.as_ref().map(|pane| pane.key))
            || frame.extent().width() != WIDTH
            || frame.extent().height() != HEIGHT
        {
            return Err(bad("stale or wrong-sized AE02 preview pixels"));
        }
        let bgra = image::RgbaImage::from_raw(WIDTH, HEIGHT, into_gpui_bgra(frame.into_rgba()))
            .ok_or_else(|| bad("invalid fixed AE02 preview pixels"))?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(bgra)]));
        if let Some(previous) = pane.replace(Pane { key, image }) {
            cx.drop_image(previous.image, None);
        }
        Ok(())
    }

    fn handle(&mut self, result: io::Result<()>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            eprintln!("Не удалось продолжить локальный AE02: {error}");
            self.stop.fail();
            self.clear(cx);
        }
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.routes.phase = Phase::Stopped;
        self.armed = None;
        for pane in self.panes.iter_mut().filter_map(Option::take) {
            cx.drop_image(pane.image, None);
        }
        for bounds in &self.bounds {
            bounds.set(None);
        }
        cx.notify();
    }

    fn sync_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stop.client.is_stopping() {
            return;
        }
        let slot = SLOTS.into_iter().find(|&slot| {
            self.ready()
                && window.is_window_active()
                && window.scale_factor() == 1.
                && self.focus[index(slot)].is_focused(window)
        });
        let result = self.routes.focus(slot).and_then(|command| {
            if let Some(command) = command {
                self.armed = None;
                self.stop.client.send(command)?;
            }
            Ok(())
        });
        self.handle(result, cx);
        cx.notify();
    }

    fn point(&self, slot: Slot, value: Point<Pixels>) -> Option<(f32, f32)> {
        let bounds = self.bounds[index(slot)].get()?;
        let offset = value - bounds.origin;
        let (x, y) = (f32::from(offset.x), f32::from(offset.y));
        (bounds.contains(&value)
            && (0.0..WIDTH as f32).contains(&x)
            && (0.0..HEIGHT as f32).contains(&y))
        .then_some((x, y))
    }

    fn pointer(
        &self,
        slot: Slot,
        value: Point<Pixels>,
        kind: u8,
        amount: f32,
        window: &Window,
    ) -> Option<RoutedInput> {
        if self.stop.client.is_stopping()
            || !self.ready()
            || !window.is_window_active()
            || window.scale_factor() != 1.
            || !self.focus[index(slot)].is_focused(window)
        {
            return None;
        }
        let (x, y) = self.point(slot, value)?;
        self.routes
            .input(slot, Control::Pointer(kind, x, y, amount))
    }

    fn down(
        &mut self,
        slot: Slot,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.armed = None;
        if event.first_mouse
            || event.modifiers != Modifiers::default()
            || !self.ready()
            || !window.is_window_active()
            || window.scale_factor() != 1.
            || self.point(slot, event.position).is_none()
            || self.stop.client.is_stopping()
        {
            return;
        }
        if let Some(input) = self.pointer(slot, event.position, b'D', 0., window) {
            self.armed = Some((slot, input.focus));
        } else {
            // A click that changes focus is never replayed after confirmation.
            window.focus(&self.focus[index(slot)], cx);
            self.sync_focus(window, cx);
        }
    }

    fn scroll(
        &mut self,
        slot: Slot,
        event: &gpui::ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let dy = f32::from(event.delta.pixel_delta(px(16.)).y);
        if event.modifiers == Modifiers::default()
            && dy.is_finite()
            && dy != 0.
            && let Some(input) = self.pointer(slot, event.position, b'W', dy, window)
        {
            let result = self.stop.client.send(Command::Input(input));
            #[cfg(debug_assertions)]
            if slot == Slot::A
                && self.stop.life.proof_wheel_queued.get() == Some(false)
                && result.is_ok()
            {
                self.stop.life.proof_wheel_queued.set(Some(true));
            }
            self.handle(result, cx);
        }
    }

    fn click(&mut self, slot: Slot, event: &ClickEvent, window: &Window, cx: &mut Context<Self>) {
        let Some((armed, focus)) = self.armed.take() else {
            return;
        };
        let ClickEvent::Mouse(mouse) = event else {
            return;
        };
        if armed != slot || mouse.up.modifiers != Modifiers::default() {
            return;
        }
        let (Some(movement), Some(down), Some(up)) = (
            self.pointer(slot, mouse.down.position, b'M', 0., window),
            self.pointer(slot, mouse.down.position, b'D', 0., window),
            self.pointer(slot, mouse.up.position, b'U', 0., window),
        ) else {
            return;
        };
        if [movement.focus, down.focus, up.focus] == [focus; 3] {
            let result = self.stop.client.click([movement, down, up]);
            self.handle(result, cx);
        }
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let supported = window.scale_factor() == 1.;
        let ready = supported && self.ready() && !self.stop.client.is_stopping();
        let colors = aether::theme::Theme::System.palette(matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ));
        let status = if !supported {
            "Локальное разделение доступно только при масштабе 100%"
        } else if self.stop.life.failed.get() {
            "Не удалось открыть локальные страницы"
        } else if ready {
            "Локальные страницы"
        } else {
            "Ожидаем локальные страницы Servo"
        };
        div()
            .id("local-split-preview")
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(12.))
            .m(px(16.))
            .child(
                div()
                    .id("local-split-status")
                    .role(Role::Status)
                    .child(status),
            )
            .when(ready, |root| {
                root.child(div().flex().gap(px(12.)).children(SLOTS.map(|slot| {
                    let i = index(slot);
                    let (id, label) = match slot {
                        Slot::A => ("local-split-a", "Локальная панель A"),
                        Slot::B => ("local-split-b", "Локальная панель B"),
                    };
                    let hit = Rc::clone(&self.bounds[i]);
                    let image = self.panes[i].as_ref().expect("ready pane").image.clone();
                    div()
                        .id(id)
                        .role(Role::WebView)
                        .aria_label(label)
                        .relative()
                        .flex_none()
                        .w(px(WIDTH as f32 + 4.))
                        .h(px(HEIGHT as f32 + 4.))
                        .border_2()
                        .border_color(gpui::transparent_black())
                        .overflow_hidden()
                        .track_focus(&self.focus[i])
                        .focus(|pane| pane.border_color(rgb(colors.accent)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event, window, cx| {
                                this.down(slot, event, window, cx);
                            }),
                        )
                        .on_click(cx.listener(move |this, event, window, cx| {
                            this.click(slot, event, window, cx);
                        }))
                        .on_scroll(cx.listener(move |this, event, window, cx| {
                            this.scroll(slot, event, window, cx);
                        }))
                        .child(
                            div()
                                .relative()
                                .w(px(WIDTH as f32))
                                .h(px(HEIGHT as f32))
                                .overflow_hidden()
                                .child(gpui::img(image).size_full())
                                .child(
                                    gpui::canvas(
                                        move |bounds, _, _| hit.set(Some(bounds)),
                                        |_, (), _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                ),
                        )
                })))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_bridge::split::{BindingGeneration, FrameSequence, FrameTag, PageEvent};

    fn id(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn event(session: SessionId, body: Event) -> Message<Event> {
        Message { session, body }
    }

    fn start(slot: Slot, port: u16) -> Event {
        Event::Page(
            PageEvent::new(
                surface(slot).view,
                PageField::Url,
                format!("http://127.0.0.1:{port}/"),
            )
            .unwrap(),
        )
    }

    fn key(session: SessionId, sequence: u64) -> FrameKey {
        FrameKey {
            session,
            tag: FrameTag {
                surface: surface(Slot::A),
                sequence: FrameSequence::new(sequence).unwrap(),
            },
        }
    }

    #[test]
    fn pair_waits_for_a_accepted_local_root_in_either_order() {
        let session = id(7);
        for url_first in [true, false] {
            let mut routes = Routes::new(session);
            assert!(matches!(
                routes.hello().unwrap(),
                Command::Change(OPEN_A, Change::Open(_))
            ));
            let root = start(Slot::A, 43001);
            let applied = Event::Applied(OPEN_A);
            let [first, second] = if url_first {
                [root, applied]
            } else {
                [applied, root]
            };
            assert!(routes.event(event(session, first)).unwrap().is_none());
            assert!(matches!(
                routes.event(event(session, second)).unwrap(),
                Some(Command::Change(OPEN_B, Change::Open(_)))
            ));
            assert!(routes.event(event(session, start(Slot::B, 43002))).is_err());
            assert!(
                routes
                    .event(event(session, start(Slot::B, 43001)))
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                routes
                    .event(event(session, Event::Applied(OPEN_B)))
                    .unwrap(),
                Some(Command::Change(SPLIT, Change::SetSplit(true)))
            );
            assert!(
                routes
                    .event(event(session, Event::Applied(SPLIT)))
                    .unwrap()
                    .is_none()
            );
            assert_eq!(routes.phase, Phase::Visible);
        }
    }

    #[test]
    fn preview_converts_owned_rgba_to_gpui_bgra_in_place() {
        let rgba = vec![37, 36, 44, 255, 105, 74, 176, 255, 232, 225, 250, 192];
        let allocation = rgba.as_ptr();
        let bgra = into_gpui_bgra(rgba);
        assert_eq!(bgra.as_ptr(), allocation);
        assert_eq!(
            bgra,
            [44, 36, 37, 255, 176, 74, 105, 255, 250, 225, 232, 192]
        );
    }

    #[test]
    fn same_logical_slot_cannot_get_old_session_pixels_or_focus() {
        let session = id(7);
        let mut routes = Routes::new(session);
        routes.phase = Phase::Visible;
        let focus = match routes.focus(Some(Slot::A)).unwrap() {
            Some(Command::SetFocus(focus)) => focus,
            _ => panic!("expected focus request"),
        };
        let click = || Control::Pointer(b'D', 8., 11., 0.);
        assert!(
            routes
                .event(event(id(6), Event::FocusConfirmed(focus)))
                .is_err()
        );
        assert!(routes.input(Slot::A, click()).is_none());
        routes
            .event(event(session, Event::FocusConfirmed(focus)))
            .unwrap();
        assert!(routes.input(Slot::A, click()).is_some());
        assert!(routes.input(Slot::B, click()).is_none());
        assert!(!routes.accepts_frame(key(id(6), 2), None));
        let mut wrong_binding = key(session, 2);
        wrong_binding.tag.surface.view.generation = BindingGeneration::new(8).unwrap();
        assert!(!routes.accepts_frame(wrong_binding, None));
        assert!(!routes.accepts_frame(key(session, 1), Some(key(session, 1))));
        assert!(routes.accepts_frame(key(session, 2), Some(key(session, 1))));
        routes.focus(None).unwrap();
        assert!(routes.input(Slot::A, click()).is_none());
    }
}
