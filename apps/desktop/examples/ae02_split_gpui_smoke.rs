//! Manual native diagnostic for two simultaneous AE02 local surfaces.
//! It does not initialize the production browser, UA navigation or profiles.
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

struct SplitWindow {
    state: PairState,
    mode: RunMode,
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

struct Check {
    page: gpui::Entity<SplitWindow>,
    deadline: Instant,
    saw_pair: bool,
}

impl Check {
    fn schedule(self, window: &Window) {
        window.on_next_frame(move |window, cx| self.advance(window, cx));
    }

    fn advance(mut self, window: &mut Window, cx: &mut App) {
        let page = self.page.read(cx);
        if matches!(page.state.phase, Phase::Stopped) || page.failed.get() {
            eprintln!("AE02 GPUI check lost the local host before finishing");
            window.remove_window();
            return;
        }
        if Instant::now() >= self.deadline {
            eprintln!(
                "AE02 GPUI check timed out (owned local pair observed: {})",
                self.saw_pair
            );
            window.remove_window();
            return;
        }
        if !self.saw_pair && page.starting_pair_is_painted() {
            self.saw_pair = true;
            println!(
                "Aether AE02 GPUI check: attached live A/B start images to the diagnostic window"
            );
        }
        window.refresh();
        self.schedule(window);
    }
}

fn main() -> io::Result<()> {
    let (mode, path) = options(std::env::args_os().skip(1))?;
    let checked = Rc::new(Cell::new(false));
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
            let page = cx.new(|cx| {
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
                    panes: [None, None],
                    link: client,
                    failed: app_failed,
                }
            });
            if mode == RunMode::Check {
                Check {
                    page: page.clone(),
                    deadline: Instant::now() + CHECK_LIMIT,
                    saw_pair: false,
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
    fn separate_start_link_and_about_pixel_evidence() {
        let start = [243, 243, 247, 255];
        let stride = WIDTH as usize * 4;
        let mut pixels = start.repeat(WIDTH as usize * HEIGHT as usize);
        let empty = FrameEvidence::sample(&pixels);
        assert!(empty.painted && !empty.about && empty.link.is_none());
        for pixel in pixels[100 * stride + 40 * 4..100 * stride + 80 * 4].chunks_exact_mut(4) {
            pixel.copy_from_slice(&[105, 74, 176, 255]);
        }
        let start_link = FrameEvidence::sample(&pixels);
        assert_eq!(start_link.link, Some((59, 95)));
        assert_ne!(start_link.signature, empty.signature);
        for pixel in pixels[32 * stride + 40 * 4..32 * stride + 64 * 4].chunks_exact_mut(4) {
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
