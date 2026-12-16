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
            if viewport.origin.x != px(8.)
                || (viewport.origin.x + viewport.size.width + px(8.) - window_size.width).abs()
                    > px(1.)
                || viewport.origin.y < px(60.)
                || viewport.origin.y + viewport.size.height > window_size.height
            {
                eprintln!(
                    "Web content overlaps the toolbar or exceeds its window: {viewport:?}, {window_size:?}"
                );
                window.remove_window();
                return;
            }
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
            9 => ("ctrl-=", address && !closed && page.page_zoom == 100),
            10 if page.page_zoom != 110 => {
                self.schedule(window);
                return;
            }
            10 => ("ctrl-0", address && !closed),
            11 | 14 | 18 if page.page_zoom != 100 && !closed => {
                self.schedule(window);
                return;
            }
            // The zoom reset must be the next tab stop after the address.
            11 => ("ctrl-=", address && !closed),
            12 if page.page_zoom != 110 => {
                self.schedule(window);
                return;
            }
            12 => ("tab", address && !closed),
            13 => ("enter", page.zoom_focus.is_focused(window) && !closed),
            14 => ("ctrl-l", web && !closed),
            15 => ("ctrl--", address && !closed),
            16 if page.page_zoom != 90 => {
                self.schedule(window);
                return;
            }
            16 => ("tab", address && !closed),
            17 => ("space", page.zoom_focus.is_focused(window) && !closed),
            _ => {
                self.passed.set(web && !closed && page.page_zoom == 100);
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
        println!("Aether: keyboard focus, close/restore and zoom passed");
    }
}
