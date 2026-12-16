//! Exercise the real browser chrome, without a second implementation of its state.
//! This example shares the binary's private UI rather than exporting test hooks.
include!("../src/window.rs");

use std::time::{Duration, Instant};

struct KeyboardProbe {
    page: gpui::Entity<StartPage>,
    stage: usize,
    close_after_frame: bool,
    disconnect_after_frame: bool,
    restart_after_disconnect: bool,
    previous_route: Option<StreamRoute>,
    title_reset_requested: Rc<Cell<bool>>,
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

        if self.restart_after_disconnect && self.stage >= 2 {
            self.advance_restart(window, cx);
            return;
        }

        let page = self.page.read(cx);
        if self.disconnect_after_frame {
            if self.previous_route.is_none()
                && page.frame.is_some()
                && let Some(origin) = page.local_origin.as_ref()
                && !page.page_title.is_empty()
                && !page.loading
                && page.bounds.get().size.width > px(0.)
                && page.bounds.get().size.height > px(0.)
            {
                let expected_title = window_title(&page.page_title, page.closed);
                let about = origin.join("/about").expect("local about page");
                if self.stage == 0 {
                    // The initial page is titled Aether, so it cannot expose a
                    // native title left behind by a normal disconnect.
                    let before = page.address.clone();
                    self.page.update(cx, |page, cx| {
                        page.address_input.select_all();
                        page.address_input.insert(&page.address, about.as_str());
                        page.submit_address(cx);
                        assert_eq!(page.address, before, "queued URL is not yet committed");
                        assert_eq!(page.address_value(), before, "navigation was not queued");
                    });
                    self.stage = 1;
                } else if page.address == about.as_str()
                    && !page.title_changed
                    && expected_title != "Aether"
                {
                    let native_title = window.window_title();
                    assert!(native_title.is_empty() || native_title == expected_title);
                    let route = StreamRoute {
                        binding: page.registry.for_tab(page.tab).expect("bound live view"),
                        epoch: page.registry.engine_epoch(),
                    };
                    assert!(route.current(&page.registry, page.tab));
                    self.previous_route = Some(route);
                    // Close only this example's command pipe. The real host exits on
                    // EOF; the normal reader must then retire the view on its own.
                    self.page.update(cx, |page, cx| {
                        assert!(page.input.take().is_some());
                        cx.notify();
                    });
                }
            } else if let Some(previous) = self.previous_route
                && page.registry.engine_epoch() != previous.epoch
            {
                if page.title_changed {
                    // The notification may arrive just before the render that
                    // applies the title. Check again after that render.
                    window.refresh();
                    self.schedule(window);
                    return;
                }
                let native_title = window.window_title();
                let title_reset = self.title_reset_requested.get()
                    && (native_title.is_empty() || native_title == "Aether");
                let retired = title_reset
                    && !previous.current(&page.registry, page.tab)
                    && page.registry.for_tab(page.tab).is_none()
                    && page.registry.lookup(previous.binding.view()).is_none()
                    && page.frame.is_none()
                    && page.cursor == gpui::CursorStyle::Arrow
                    && page.bounds.get() == Bounds::default()
                    && page.last_size.get() == (0, 0, 0)
                    && page.scale.get() == 1.
                    && page.input.is_none()
                    && page.local_origin.is_none()
                    && page.page_title.is_empty()
                    && page.address.is_empty()
                    && !page.loading
                    && page.status == "Нет связи с Servo";
                if self.restart_after_disconnect && retired {
                    if page.can_restart_engine() {
                        let focus = page.restart_focus.clone();
                        window.focus(&focus, cx);
                        self.stage = 2;
                    }
                    window.refresh();
                    self.schedule(window);
                    return;
                }
                if !retired {
                    eprintln!(
                        "Stale state after EOF: frame={}, origin={}, title={:?}, native_title={native_title:?}, title_reset={title_reset}, loading={}",
                        page.frame.is_some(),
                        page.local_origin.is_some(),
                        page.page_title,
                        page.loading
                    );
                }
                self.passed.set(retired);
                window.remove_window();
                return;
            }
            window.refresh();
            self.schedule(window);
            return;
        }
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
            let toolbar = match std::env::var("AETHER_TOOLBAR_DENSITY").as_deref() {
                Ok("compact") => px(44.),
                Ok("airy") => px(60.),
                _ => px(52.),
            };
            if viewport.origin.x != inset
                || (viewport.origin.x + viewport.size.width + inset - window_size.width).abs()
                    > px(1.)
                || viewport.origin.y != toolbar + inset
                || (viewport.origin.y + viewport.size.height + inset - window_size.height).abs()
                    > px(1.)
            {
                eprintln!(
                    "Unexpected WebContent bounds: {viewport:?}, window={window_size:?}, inset={inset:?}, toolbar={toolbar:?}"
                );
                window.remove_window();
                return;
            }
            println!(
                "Aether: viewport={viewport:?}, window={window_size:?}, inset={inset:?}, toolbar={toolbar:?}"
            );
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

    fn advance_restart(mut self, window: &mut Window, cx: &mut App) {
        let page = self.page.read(cx);
        if self.stage == 2 {
            assert!(page.can_restart_engine(), "owned Servo has not been reaped");
            assert!(page.restart_focus.is_focused(window));
            let enter = gpui::Keystroke::parse("enter").unwrap();
            window.dispatch_keystroke(enter.clone(), cx);
            window.dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: enter }),
                cx,
            );
            assert!(
                self.page.read(cx).input.is_some(),
                "activating the actual restart button did not launch a stream"
            );
            self.stage = 3;
        } else {
            let previous = self.previous_route.expect("retired original stream");
            let at_start = page.local_origin.as_ref().is_some_and(|url| {
                url.host_str() == Some("127.0.0.1")
                    && url.path() == "/"
                    && page.address == url.as_str()
            });
            let restarted = page.tab == previous.binding.tab()
                && page.registry.engine_epoch() != previous.epoch
                && page
                    .registry
                    .for_tab(page.tab)
                    .is_some_and(|binding| binding != previous.binding)
                && !previous.current(&page.registry, page.tab)
                && !page.closed
                && page.input.is_some()
                && page.frame.is_some()
                && !page.loading
                && at_start
                && page.page_title == "Aether"
                && page.address_value() == page.address
                && page.page_zoom == 100;
            if restarted {
                self.passed.set(true);
                window.remove_window();
                return;
            }
        }
        window.refresh();
        self.schedule(window);
    }
}

// Drive the production address field inside this example's own hidden window.
async fn check_address_editor(handle: gpui::AnyWindowHandle, cx: &mut gpui::AsyncApp) -> bool {
    if handle
        .update(cx, |_, window, _| window.resize(size(px(840.), px(480.))))
        .is_err()
    {
        return false;
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut stage = 0;
    while Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
        let result = handle.update(cx, |view, window, cx| {
            let actual_size = window.viewport_size();
            if actual_size.width < px(800.) || actual_size.height < px(440.) {
                return None;
            }
            window.draw(cx).clear(cx);
            let entity = view.downcast::<StartPage>().unwrap();
            let page = entity.read(cx);
            page.frame.as_ref()?;
            let origin = page.local_origin.as_ref()?;
            let about = origin.join("about").unwrap();
            let address = page.address_focus.is_focused(window);
            let web = page.focus.is_focused(window);
            let key = match stage {
                0 if page.address != origin.as_str() || page.loading => return None,
                0 => "escape",
                1 => {
                    assert!(web && !address);
                    "ctrl-l"
                }
                2 => {
                    assert!(address && !web);
                    "text"
                }
                3 => {
                    assert_eq!(page.address_value(), origin.join("aoutx").unwrap().as_str());
                    "end"
                }
                4 | 6..=8 => "left",
                5 => "delete",
                9 => {
                    assert_eq!(page.address_value(), origin.join("aout").unwrap().as_str());
                    "b"
                }
                10 => {
                    assert_eq!(page.address_value(), about.as_str());
                    assert_eq!(page.address, origin.as_str());
                    "enter"
                }
                11 if page.address != about.as_str()
                    || !page.page_title.starts_with("О проекте")
                    || page.loading =>
                {
                    return None;
                }
                11 => "ctrl-l",
                12 => "delete",
                13 => {
                    assert_eq!(page.address_value(), "");
                    assert_eq!(page.address, about.as_str());
                    "enter"
                }
                14 => "escape",
                15 => {
                    assert!(web && !address);
                    assert_eq!(page.address_value(), about.as_str());
                    "alt-left"
                }
                _ if page.address != origin.as_str() || page.loading => return None,
                _ => return Some(true),
            };
            let mut keystroke = gpui::Keystroke::parse(key).unwrap();
            if key == "text" {
                keystroke.key_char = Some(origin.join("aoutx").unwrap().to_string());
            }
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
                cx,
            );
            if stage == 13 {
                let page = entity.read(cx);
                assert_eq!(page.status, "Введите адрес страницы");
                assert_eq!(page.address, about.as_str());
            }
            stage += 1;
            None
        });
        match result {
            Ok(Some(passed)) => return passed,
            Ok(None) => {}
            Err(error) => {
                eprintln!("Address editor smoke could not update its window: {error}");
                return false;
            }
        }
    }
    eprintln!("Address editor smoke timed out at stage {stage}");
    false
}

fn main() {
    let edit_address = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--edit-address");
    let close_after_frame = std::env::args()
        .skip(1)
        .any(|arg| arg == "--close-after-frame");
    let restart_after_disconnect = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--restart-after-disconnect");
    let disconnect_after_frame = restart_after_disconnect
        || std::env::args()
            .skip(1)
            .any(|arg| arg == "--disconnect-after-frame");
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
    let address_passed = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = WindowOptions {
            focus: !edit_address,
            show: !edit_address,
            ..WindowOptions::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Aether • Keyboard smoke");
            let page = cx.new(|cx| StartPage::new(TabId::new(1).unwrap(), host, window, cx));
            let title_reset_requested = Rc::new(Cell::new(false));
            if disconnect_after_frame {
                let observed = title_reset_requested.clone();
                // Some GPUI backends do not expose their current native title.
                // Observe the EOF invalidation before render consumes it there.
                cx.observe(&page, move |page, cx| {
                    let page = page.read(cx);
                    if page.status == "Нет связи с Servo"
                        && page.registry.for_tab(page.tab).is_none()
                        && page.title_changed
                    {
                        observed.set(true);
                    }
                })
                .detach();
            }
            if !edit_address {
                KeyboardProbe {
                    page: page.clone(),
                    stage: 0,
                    close_after_frame,
                    disconnect_after_frame,
                    restart_after_disconnect,
                    previous_route: None,
                    title_reset_requested,
                    deadline: Instant::now() + Duration::from_secs(10),
                    passed: finished,
                }
                .schedule(window);
            }
            page
        });
        cx.spawn(async move |cx| match open.await {
            Ok(handle) if edit_address => {
                address_passed.set(check_address_editor(handle.into(), cx).await);
                cx.update(|cx| cx.quit());
            }
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                eprintln!("Opening GPUI window failed: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    assert!(passed.get(), "GPUI smoke failed");
    if edit_address {
        println!("Aether: address editing, empty draft, local navigation and focus passed");
    } else if restart_after_disconnect {
        println!("Aether: reaped Servo and opened the local start page with a new binding");
    } else if disconnect_after_frame {
        println!("Aether: disconnected Servo view retired");
    } else if close_after_frame {
        println!("Aether: live Servo frame displayed; app close requested");
    } else {
        println!("Aether: keyboard focus, close/restore and zoom passed");
    }
}
