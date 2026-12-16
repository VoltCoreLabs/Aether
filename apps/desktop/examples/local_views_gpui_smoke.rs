//! Native diagnostic, not production tabs or concurrent split rendering.
use aether::theme::Theme;
use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    presentation::{Activation, FrameStamp, Presentation},
    registry::{Binding, Registry, ViewId},
};
use gpui::{
    App, Context, FocusHandle, KeyBinding, Render, RenderImage, Role, Window, WindowOptions, div,
    prelude::*, px, rgb,
};
use render_bridge::{Packet, handshake, read_packet};
use std::cell::Cell;
use std::io::{self, BufReader, Write};
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

gpui::actions!(pair_smoke, [NextFixtureControl]);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Page {
    A,
    B,
}

impl Page {
    fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::A => "Локальная страница A",
            Self::B => "Локальная страница B",
        }
    }
    fn command(self) -> u8 {
        match self {
            Self::A => b'A',
            Self::B => b'B',
        }
    }
    fn acknowledgment(self) -> &'static str {
        match self {
            Self::A => "PAIR=A",
            Self::B => "PAIR=B",
        }
    }
    fn pixel(self) -> [u8; 4] {
        match self {
            Self::A => [64, 160, 64, 255],
            Self::B => [136, 70, 136, 255],
        }
    }
}

struct Routes {
    registry: Registry,
    bindings: [Binding; 2],
    presentation: Presentation,
}

impl Routes {
    fn new() -> Self {
        let mut state = BrowserState::default();
        let profile_id = ProfileId::new(1).unwrap();
        let workspace_id = WorkspaceId::new(1).unwrap();
        let window_id = WindowId::new(1).unwrap();
        for command in [
            BrowserCommand::CreateProfile {
                id: profile_id,
                name: "Local".into(),
            },
            BrowserCommand::CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Pair".into(),
            },
            BrowserCommand::OpenWindow {
                id: window_id,
                profile_id,
                workspace_id,
            },
        ] {
            state.dispatch(command).unwrap();
        }
        let mut registry = Registry::default();
        let bindings = [1, 2].map(|id| {
            let tab = TabId::new(id).unwrap();
            state
                .dispatch(BrowserCommand::OpenTab { id: tab, window_id })
                .unwrap();
            registry
                .bind(&state, window_id, tab, ViewId::new(id).unwrap())
                .unwrap()
        });
        Self {
            registry,
            bindings,
            presentation: Presentation::default(),
        }
    }

    fn select(&mut self, page: Page) -> Request {
        let activation = self
            .presentation
            .activate(&self.registry, self.bindings[page.index()])
            .expect("local fixture bindings stay live");
        Request { page, activation }
    }

    fn accept(&mut self, frame: Frame) -> Option<(Page, Arc<RenderImage>)> {
        if !self.presentation.accept(&self.registry, &frame.stamp) {
            return None;
        }
        let image = RenderImage::new(vec![image::Frame::new(frame.image)]);
        Some((frame.page, Arc::new(image)))
    }
}

struct Request {
    page: Page,
    activation: Activation,
}

impl Request {
    fn capture(self, image: image::RgbaImage) -> Frame {
        // The fixture returns exactly one frame per selection.
        Frame {
            page: self.page,
            stamp: self.activation.stamp(NonZeroU64::MIN),
            image,
        }
    }
}

#[derive(Clone)]
struct Frame {
    page: Page,
    stamp: FrameStamp,
    image: image::RgbaImage,
}
type Reply = Result<Option<Frame>, String>;

fn read_frame(reader: &mut impl io::Read, request: Request) -> io::Result<Frame> {
    let page = request.page;
    let bad = |message| io::Error::new(io::ErrorKind::InvalidData, message);
    if !matches!(read_packet(reader)?, Packet::Event(value) if value == page.acknowledgment()) {
        return Err(bad("local fixture acknowledged the wrong view"));
    }
    let Packet::Frame {
        width: 320,
        height: 180,
        rgba,
    } = read_packet(reader)?
    else {
        return Err(bad("expected one 320x180 local frame"));
    };
    let image = image::RgbaImage::from_raw(320, 180, rgba).ok_or_else(|| bad("bad local image"))?;
    if image.get_pixel(160, 90).0 != page.pixel() {
        return Err(bad("the selected live page rendered the wrong color"));
    }
    Ok(request.capture(image))
}

fn exchange(
    child: &mut Child,
    requests: mpsc::Receiver<Request>,
    replies: &async_channel::Sender<Reply>,
) -> io::Result<()> {
    let mut pipe = child.stdin.take().expect("local fixture stdin");
    let mut reader = BufReader::new(child.stdout.take().expect("local fixture stdout"));
    handshake(&mut reader)?;
    let mut delayed_a = None;
    for request in requests {
        pipe.write_all(&[request.page.command()])?;
        pipe.flush()?;
        let frame = read_frame(&mut reader, request)?;
        // Replay a copy of the real first A through the same bounded queue.
        // On return its pixels and binding still match, but its activation must not.
        if frame.page == Page::A {
            if let Some(delayed) = delayed_a.take() {
                if replies.send_blocking(Ok(Some(delayed))).is_err() {
                    break;
                }
            } else {
                delayed_a = Some(frame.clone());
            }
        }
        if replies.send_blocking(Ok(Some(frame))).is_err() {
            break;
        }
    }
    // Dropping the owned stdin makes the fixture shut down its two WebViews.
    Ok(())
}

fn start_fixture(
    binary: PathBuf,
    requests: mpsc::Receiver<Request>,
    replies: async_channel::Sender<Reply>,
) {
    std::thread::spawn(move || {
        let run = || -> io::Result<()> {
            let mut child = Command::new(binary)
                .env_remove("AETHER_GPU")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let result = exchange(&mut child, requests, &replies);
            let status = child.wait()?;
            result?;
            if !status.success() {
                return Err(io::Error::other(format!(
                    "local fixture exited with {status}"
                )));
            }
            Ok(())
        };
        let _ = replies.send_blocking(run().map(|()| None).map_err(|error| error.to_string()));
    });
}

struct PairUi {
    focus: [FocusHandle; 2],
    request: Option<mpsc::SyncSender<Request>>,
    routes: Routes,
    rejected: Option<NonZeroU64>,
    pending: bool,
    active: Option<(Page, Arc<RenderImage>)>,
    ended: bool,
    error: Option<String>,
}

impl PairUi {
    fn select(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.pending
            || self
                .active
                .as_ref()
                .is_some_and(|(active, _)| *active == page)
        {
            return;
        }
        if let Some(request) = &self.request {
            if request.try_send(self.routes.select(page)).is_err() {
                self.error = Some("failed to queue local view selection".into());
                return;
            }
            self.pending = true;
            if let Some((_, image)) = self.active.take() {
                cx.drop_image(image, None);
            }
            cx.notify();
        }
    }
}

impl Render for PairUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Theme::System.palette(matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ));
        let current = self.active.as_ref().map(|(page, _)| *page);
        div()
            .id("local-pair-smoke")
            .p(px(8.))
            .size_full()
            .bg(rgb(colors.window))
            .on_action(cx.listener(|_, _: &NextFixtureControl, window, cx| window.focus_next(cx)))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .mb(px(8.))
                    .children([Page::A, Page::B].map(|page| {
                        div()
                            .id(page.label())
                            .role(Role::Button)
                            .aria_label(page.label())
                            .track_focus(&self.focus[page.index()])
                            .px(px(12.))
                            .py(px(8.))
                            .rounded(px(10.))
                            .text_color(rgb(colors.text))
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .bg(rgb(if current == Some(page) {
                                colors.active
                            } else {
                                colors.surface
                            }))
                            .focus_visible(|style| style.border_color(rgb(colors.accent)))
                            .on_key_down(cx.listener(
                                move |ui, event: &gpui::KeyDownEvent, _, cx| {
                                    if event.keystroke.key == "enter" {
                                        ui.select(page, cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.select(page, cx)))
                            .child(page.label())
                    })),
            )
            .when_some(
                self.active.as_ref().map(|(_, image)| image.clone()),
                |root, image| root.child(gpui::img(image).w(px(320.)).h(px(180.)).rounded(px(14.))),
            )
    }
}

fn press(key: &'static str, window: &mut Window, cx: &mut App) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    window.dispatch_keystroke(keystroke.clone(), cx);
    window.dispatch_event(
        gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
        cx,
    );
}

struct Probe {
    page: gpui::Entity<PairUi>,
    stage: u8,
    deadline: Instant,
    passed: Rc<Cell<bool>>,
}

impl Probe {
    fn schedule(self, window: &Window) {
        window.on_next_frame(move |window, cx| self.advance(window, cx));
    }

    fn advance(mut self, window: &mut Window, cx: &mut App) {
        let page = self.page.read(cx);
        if let Some(error) = &page.error {
            eprintln!("Local pair: {error}");
            window.remove_window();
            return;
        }
        if Instant::now() >= self.deadline {
            eprintln!("Local pair timed out at stage {}", self.stage);
            window.remove_window();
            return;
        }
        let current = page.active.as_ref().map(|(page, _)| *page);
        match self.stage {
            0 | 2 if current == Some(if self.stage == 0 { Page::A } else { Page::B }) => {
                let first = self.stage == 0;
                assert!(page.focus[usize::from(!first)].is_focused(window));
                println!(
                    "GPUI rendered the active local frame {:?}",
                    current.unwrap()
                );
                press("tab", window, cx);
                self.stage += 1;
            }
            1 | 3 => {
                assert!(page.focus[usize::from(self.stage == 1)].is_focused(window));
                press("enter", window, cx);
                self.stage += 1;
            }
            4 if current == Some(Page::A) => {
                assert!(page.focus[Page::A.index()].is_focused(window));
                assert_eq!(page.rejected, Some(NonZeroU64::MIN));
                println!(
                    "GPUI rejected the first A replay and rendered the returned local frame A"
                );
                self.page.update(cx, |page, _| {
                    drop(page.request.take());
                });
                self.stage = 5;
            }
            5 if page.ended => {
                self.passed.set(true);
                window.remove_window();
                return;
            }
            _ => {}
        }
        window.refresh();
        self.schedule(window);
    }
}

fn main() {
    let binary = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("path to local_views_gpui_fixture"),
    );
    assert!(binary.is_file(), "build the local view fixture first");
    let (to_fixture, requests) = mpsc::sync_channel(1);
    let (replies, from_fixture) = async_channel::bounded(1);
    start_fixture(binary, requests, replies);
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.bind_keys([KeyBinding::new("tab", NextFixtureControl, None)]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let open = cx.open_window(WindowOptions::default(), move |window, cx| {
            window.set_window_title("Aether • Local pair smoke");
            let page = cx.new(|cx| {
                let focus = [
                    cx.focus_handle().tab_stop(true),
                    cx.focus_handle().tab_stop(true),
                ];
                window.focus(&focus[0], cx);
                cx.spawn(async move |entity, cx| {
                    while let Ok(reply) = from_fixture.recv().await {
                        if entity
                            .update(cx, |page: &mut PairUi, cx| {
                                match reply {
                                    Ok(Some(frame)) => {
                                        let number = frame.stamp.activation().number();
                                        if let Some(active) = page.routes.accept(frame) {
                                            page.active = Some(active);
                                            page.pending = false;
                                        } else {
                                            assert!(page.pending && page.active.is_none());
                                            page.rejected = Some(number);
                                        }
                                    }
                                    Ok(None) => page.ended = true,
                                    Err(error) => page.error = Some(error),
                                }
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
                let mut routes = Routes::new();
                to_fixture
                    .try_send(routes.select(Page::A))
                    .expect("start the first local view");
                PairUi {
                    focus,
                    request: Some(to_fixture),
                    routes,
                    rejected: None,
                    pending: true,
                    active: None,
                    ended: false,
                    error: None,
                }
            });
            Probe {
                page: page.clone(),
                stage: 0,
                deadline: Instant::now() + Duration::from_secs(20),
                passed: finished,
            }
            .schedule(window);
            page
        });
        cx.spawn(async move |cx| match open.await {
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                eprintln!("Could not open the local pair window: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    assert!(passed.get(), "native local pair smoke failed");
    println!("Aether: two local views switched in one Servo and shut down");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "set AETHER_LOCAL_VIEWS_FIXTURE to the built local_views_gpui_fixture"]
    fn real_pair_replays_first_a_before_its_replacement_without_a_window() {
        let binary = std::env::var_os("AETHER_LOCAL_VIEWS_FIXTURE").unwrap();
        let (send, requests) = mpsc::sync_channel(1);
        let (replies, receive) = async_channel::bounded(1);
        start_fixture(binary.into(), requests, replies);
        let next = || receive.recv_blocking().unwrap().unwrap().unwrap();
        let mut routes = Routes::new();

        for page in [Page::A, Page::B] {
            send.send(routes.select(page)).unwrap();
            assert_eq!(routes.accept(next()).unwrap().0, page);
        }

        send.send(routes.select(Page::A)).unwrap();
        let replay = next();
        assert_eq!(replay.page, Page::A);
        assert_eq!(replay.stamp.activation().number(), NonZeroU64::MIN);
        assert!(routes.accept(replay).is_none());
        assert_eq!(routes.accept(next()).unwrap().0, Page::A);
        drop(send);
        assert!(receive.recv_blocking().unwrap().unwrap().is_none());
    }

    #[test]
    fn a_delayed_first_a_must_not_fill_the_returned_view() {
        let mut routes = Routes::new();
        let image = || image::RgbaImage::new(1, 1);
        let first = routes.select(Page::A).capture(image());
        let delayed = first.clone();
        assert_eq!(routes.accept(first).unwrap().0, Page::A);

        let second = routes.select(Page::B).capture(image());
        assert_eq!(routes.accept(second).unwrap().0, Page::B);

        let returned = routes.select(Page::A).capture(image());
        assert!(routes.accept(delayed).is_none());
        assert_eq!(routes.accept(returned).unwrap().0, Page::A);
    }
}
