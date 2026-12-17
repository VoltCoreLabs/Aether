//! Manual native diagnostic for two simultaneous AE02 local surfaces.
//! It does not initialize the production browser, UA navigation or profiles.
#[path = "ae02_split_gpui_smoke/transport.rs"]
mod transport;

use std::{cell::Cell, io, num::NonZeroU16, path::PathBuf, rc::Rc, sync::Arc};

use aether::theme::Theme;
use gpui::{
    App, Context, Render, RenderImage, Role, Window, WindowAppearance, WindowBounds, WindowOptions,
    div, prelude::*, px, rgb, size,
};
use render_bridge::split::{Change, Command, Event, Frame, FrameKey, PageField, RequestId, Slot};
use transport::{Client, HEIGHT, Notice, Transport, WIDTH, index, surface};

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

struct PaneImage {
    key: FrameKey,
    image: Arc<RenderImage>,
}

struct SplitWindow {
    state: PairState,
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
            Notice::Event(event) => self
                .state
                .event(event.body)
                .and_then(|command| command.map_or(Ok(()), |command| self.link.send(command))),
            Notice::Pixels(lease) => lease.transfer(|frame| self.install(frame, cx)),
        };
        if let Err(error) = result
            && !self.link.is_stopping()
        {
            self.failed.set(true);
            eprintln!("AE02 split example: {error}");
            self.link.stop();
            self.clear(cx);
        }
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
        let buffer = image::RgbaImage::from_raw(WIDTH, HEIGHT, frame.into_rgba())
            .ok_or_else(|| bad("invalid fixed AE02 pixels"))?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(old) = pane.replace(PaneImage { key, image }) {
            cx.drop_image(old.image, None);
        }
        Ok(())
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        for image in self.panes.iter_mut().filter_map(Option::take) {
            cx.drop_image(image.image, None);
        }
        self.state.phase = Phase::Stopped;
        self.state.pages = [None, None];
        cx.notify();
    }
}

impl Render for SplitWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::System.palette(matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ));
        let show = self.state.phase == Phase::Visible
            && self.panes.iter().all(Option::is_some)
            && self.state.pages.iter().all(Option::is_some);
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
                            .role(Role::Button)
                            .aria_label("Остановить локальный host")
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(11.))
                            .bg(rgb(colors.surface))
                            .on_click(cx.listener(|page, _, _, _| page.link.stop()))
                            .child("Остановить host"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .children(SLOTS.into_iter().map(|slot| {
                        let i = index(slot);
                        let (card, viewport, label) = match slot {
                            Slot::A => ("ae02-pane-a", "ae02-viewport-a", "Панель A"),
                            Slot::B => ("ae02-pane-b", "ae02-viewport-b", "Панель B"),
                        };
                        let path = self.state.pages[i].map_or("—", LocalPage::path);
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
                            .child(div().child(format!("{label} · {path}")))
                            .child(
                                div()
                                    .id(viewport)
                                    .role(Role::WebView)
                                    .aria_label(label)
                                    .w(px(WIDTH as f32))
                                    .h(px(HEIGHT as f32))
                                    .overflow_hidden()
                                    .rounded(px(10.))
                                    .when_some(
                                        self.panes[i].as_ref().filter(|_| show),
                                        |pane, frame| {
                                            pane.child(gpui::img(frame.image.clone()).size_full())
                                        },
                                    ),
                            )
                    })),
            )
    }
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().map(PathBuf::from).ok_or_else(|| {
        bad("usage: ae02_split_gpui_smoke <trusted built --features split-v2 host>")
    })?;
    if args.next().is_some() {
        return Err(bad("expected exactly one trusted host path"));
    }
    let Transport {
        client,
        notices,
        joined,
    } = Transport::launch(&path)?;
    let shutdown = client.clone();
    let failed = Rc::new(Cell::new(false));
    let app_failed = failed.clone();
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
            window_bounds: Some(WindowBounds::centered(None, size(px(712.), px(300.)), cx)),
            is_resizable: false,
            ..WindowOptions::default()
        };
        let open_failed = app_failed.clone();
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Aether • AE02 local split");
            cx.new(|cx| {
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
                    panes: [None, None],
                    link: client,
                    failed: app_failed,
                }
            })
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
    println!("Aether AE02: owned local host reaped after closing the stream");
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
