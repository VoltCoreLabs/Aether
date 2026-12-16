//! Native diagnostic, not production tabs or concurrent split rendering.
use aether::theme::Theme;
use gpui::{
    App, Context, FocusHandle, KeyBinding, Render, RenderImage, Role, Window, WindowOptions, div,
    prelude::*, px, rgb,
};
use render_bridge::{Packet, handshake, read_packet};
use std::cell::Cell;
use std::io::{self, BufReader, Write};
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

struct Frame(Page, image::RgbaImage);
type Reply = Result<Option<Frame>, String>;

fn read_frame(reader: &mut impl io::Read, page: Page) -> io::Result<Frame> {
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
    Ok(Frame(page, image))
}

fn exchange(
    child: &mut Child,
    requests: mpsc::Receiver<Page>,
    replies: &async_channel::Sender<Reply>,
) -> io::Result<()> {
    let mut pipe = child.stdin.take().expect("local fixture stdin");
    let mut reader = BufReader::new(child.stdout.take().expect("local fixture stdout"));
    handshake(&mut reader)?;
    for page in requests {
        pipe.write_all(&[page.command()])?;
        pipe.flush()?;
        let frame = read_frame(&mut reader, page)?;
        if replies.send_blocking(Ok(Some(frame))).is_err() {
            break;
        }
    }
    // Dropping the owned stdin makes the fixture shut down its two WebViews.
    Ok(())
}

fn start_fixture(
    binary: PathBuf,
    requests: mpsc::Receiver<Page>,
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
    request: Option<mpsc::SyncSender<Page>>,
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
        if let Some(request) = &self.request
            && request.try_send(page).is_ok()
        {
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
                println!("GPUI rendered the returned local frame A");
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
                                    Ok(Some(Frame(slot, image))) => {
                                        page.active = Some((
                                            slot,
                                            Arc::new(RenderImage::new(vec![image::Frame::new(
                                                image,
                                            )])),
                                        ));
                                        page.pending = false;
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
                to_fixture
                    .try_send(Page::A)
                    .expect("start the first local view");
                PairUi {
                    focus,
                    request: Some(to_fixture),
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
