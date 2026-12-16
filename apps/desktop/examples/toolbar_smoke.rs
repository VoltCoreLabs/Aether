//! Exercise the real browser chrome, without a second implementation of its state.
//! This example shares the binary's private UI rather than exporting test hooks.
include!("../src/window.rs");

use std::time::{Duration, Instant};

struct KeyboardProbe {
    page: gpui::Entity<StartPage>,
    stage: usize,
    close_after_frame: bool,
    deadline: Instant,
    passed: Rc<Cell<bool>>,
}

impl KeyboardProbe {
    fn schedule(self, window: &Window) {
        window.on_next_frame(move |window, cx| self.advance(window, cx));
    }

    fn advance(mut self, window: &mut Window, cx: &mut App) {
        if Instant::now() >= self.deadline {
            eprintln!("Timed out at stage {}", self.stage);
            window.remove_window();
            return;
        }

        let page = self.page.read(cx);
        if page.frame.is_none() {
            self.schedule(window);
            return;
        }
        if self.stage == 0 {
            let viewport = page.bounds.get();
            let window_size = window.viewport_size();
            // Receiving the first Servo frame can precede the next GPUI layout.
            if viewport.size.width <= px(0.) || viewport.size.height <= px(0.) {
                self.schedule(window);
                return;
            }
            let inset = if window.is_fullscreen() || window.is_simple_fullscreen() {
                px(0.)
            } else {
                match std::env::var("AETHER_VIEWPORT").as_deref() {
                    Ok("compact") => px(4.),
                    Ok("spacious") => px(16.),
                    Ok("flush") => px(0.),
                    _ => px(8.),
                }
            };
            if viewport.origin.x != inset
                || (viewport.origin.x + viewport.size.width + inset - window_size.width).abs()
                    > px(1.)
                || viewport.origin.y != px(52.) + inset
                || (viewport.origin.y + viewport.size.height + inset - window_size.height).abs()
                    > px(1.)
            {
                eprintln!(
                    "Unexpected WebContent bounds: {viewport:?}, window={window_size:?}, inset={inset:?}"
                );
                window.remove_window();
                return;
            }
            println!("Aether: viewport={viewport:?}, window={window_size:?}, inset={inset:?}");
        }
        if self.close_after_frame {
            self.passed.set(true);
            window.remove_window();
            return;
        }
        let address = page.address_focus.is_focused(window);
        let web = page.focus.is_focused(window);
        let closed = page.closed;
        // A separate frame per keystroke lets GPUI rebuild its focus tree.
        let (key, valid) = match self.stage {
            0 => ("escape", address),
            1 => ("ctrl-l", web),
            2 => ("shift-tab", address),
            3 => ("tab", !address && !web),
            4 => ("tab", address),
            5 => ("enter", !address && !web),
            6 => ("tab", closed && address),
            7 => ("space", closed && !address),
            8 => ("ctrl-l", !closed && web),
            _ => {
                self.passed.set(address && !closed);
                window.remove_window();
                return;
            }
        };
        if !valid {
            eprintln!(
                "Stage {} before {key}: address={address}, web={web}, closed={closed}",
                self.stage
            );
            window.remove_window();
            return;
        }

        let keystroke = gpui::Keystroke::parse(key).unwrap();
        window.dispatch_keystroke(keystroke.clone(), cx);
        window.dispatch_event(
            gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
            cx,
        );
        self.stage += 1;
        self.schedule(window);
    }
}

fn main() {
    let close_after_frame = std::env::args()
        .skip(1)
        .any(|arg| arg == "--close-after-frame");
    let host = std::env::var_os("AETHER_ENGINE_HOST")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../engine-host/target/debug")
                .join(format!(
                    "aether-engine-host{}",
                    std::env::consts::EXE_SUFFIX
                ))
        });
    assert!(host.is_file(), "Build apps/engine-host in debug mode first");
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let open = cx.open_window(WindowOptions::default(), move |window, cx| {
            window.set_window_title("Aether • Keyboard smoke");
            let page = cx.new(|cx| StartPage::new(TabId::new(1).unwrap(), host, window, cx));
            KeyboardProbe {
                page: page.clone(),
                stage: 0,
                close_after_frame,
                deadline: Instant::now() + Duration::from_secs(10),
                passed: finished,
            }
            .schedule(window);
            page
        });
        cx.spawn(async move |cx| match open.await {
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                eprintln!("Opening GPUI window failed: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    assert!(passed.get(), "GPUI focus or activation mismatch");
    if close_after_frame {
        println!("Aether: live Servo frame displayed; app close requested");
    } else {
        println!("Aether: keyboard focus, close and restore passed");
    }
}
