//! Exercise the real browser chrome, without a second implementation of its state.
//! This example shares the binary's private UI rather than exporting test hooks.
include!("../src/window.rs");

#[path = "toolbar_smoke/sidebar_pointer.rs"]
mod sidebar_pointer;
#[path = "toolbar_smoke/sidebar_rail.rs"]
mod sidebar_rail;
#[path = "toolbar_smoke/startup.rs"]
mod startup;
#[path = "toolbar_smoke/tab_context.rs"]
mod tab_context_smoke;
#[cfg(test)]
#[path = "toolbar_smoke/tab_status.rs"]
mod tab_status_smoke;

#[path = "toolbar_smoke/appearance_focus.rs"]
mod appearance_focus;
#[path = "toolbar_smoke/appearance_theme.rs"]
mod appearance_theme_smoke;

use std::time::{Duration, Instant};

struct KeyboardProbe {
    page: gpui::Entity<StartPage>,
    stage: usize,
    close_after_frame: bool,
    disconnect_after_frame: bool,
    restart_after_disconnect: bool,
    hidden_restart: bool,
    previous_route: Option<StreamRoute>,
    restart_tabs: usize,
    title_reset_requested: Rc<Cell<bool>>,
    deadline: Instant,
    passed: Rc<Cell<bool>>,
}

impl KeyboardProbe {
    fn schedule(self, window: &Window, cx: &mut App) {
        if !self.hidden_restart {
            window.on_next_frame(move |window, cx| self.advance(window, cx));
            return;
        }
        // Hidden windows need a draw to build the focus tree even when the
        // platform skips normal presentation callbacks.
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(32))
                .await;
            if let Err(error) = handle.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                self.advance(window, cx);
            }) {
                eprintln!("Hidden restart probe could not update its own window: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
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
                && let Some(origin) = page.local_address.origin()
                && !page.page_title.is_empty()
                && !page.loading
                && page.bounds.get().size.width > px(0.)
                && page.bounds.get().size.height > px(0.)
            {
                assert_eq!(page.content_surface(), ContentSurface::Live);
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
                    self.schedule(window, cx);
                    return;
                }
                let native_title = window.window_title();
                let title_reset = self.title_reset_requested.get()
                    && (native_title.is_empty() || native_title == "Aether");
                let retired = title_reset
                    && page.content_surface() == ContentSurface::Unavailable
                    && !previous.current(&page.registry, page.tab)
                    && page.registry.for_tab(page.tab).is_none()
                    && page.registry.lookup(previous.binding.view()).is_none()
                    && page.frame.is_none()
                    && page.cursor == gpui::CursorStyle::Arrow
                    && page.bounds.get() == Bounds::default()
                    && page.last_size.get() == (0, 0, 0)
                    && page.scale.get() == 1.
                    && page.input.is_none()
                    && page.local_address.origin().is_none()
                    && page.page_title.is_empty()
                    && page.address.is_empty()
                    && !page.loading
                    && page.status == "Нет связи с Servo";
                if retired {
                    assert_eq!(
                        page.stock_tab_activity(),
                        Some(sidebar::TabActivity::Unavailable)
                    );
                }
                if self.restart_after_disconnect && retired {
                    if page.can_restart_engine() {
                        self.stage = 2;
                    }
                    window.refresh();
                    self.schedule(window, cx);
                    return;
                }
                if !retired {
                    eprintln!(
                        "Stale state after EOF: frame={}, origin={}, title={:?}, native_title={native_title:?}, title_reset={title_reset}, loading={}",
                        page.frame.is_some(),
                        page.local_address.origin().is_some(),
                        page.page_title,
                        page.loading
                    );
                }
                self.passed.set(retired);
                window.remove_window();
                return;
            }
            window.refresh();
            self.schedule(window, cx);
            return;
        }
        if page.frame.is_none() {
            self.schedule(window, cx);
            return;
        }
        if self.stage == 0 {
            let viewport = page.bounds.get();
            let window_size = window.viewport_size();
            // Receiving the first Servo frame can precede the next GPUI layout.
            if viewport.size.width <= px(0.) || viewport.size.height <= px(0.) {
                self.schedule(window, cx);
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
                self.schedule(window, cx);
                return;
            }
            10 => ("ctrl-0", address && !closed),
            11 | 14 | 18 if page.page_zoom != 100 && !closed => {
                self.schedule(window, cx);
                return;
            }
            // The zoom reset must be the next tab stop after the address.
            11 => ("ctrl-=", address && !closed),
            12 if page.page_zoom != 110 => {
                self.schedule(window, cx);
                return;
            }
            12 => ("tab", address && !closed),
            13 => ("enter", page.zoom_focus.is_focused(window) && !closed),
            14 => ("ctrl-l", web && !closed),
            15 => ("ctrl--", address && !closed),
            16 if page.page_zoom != 90 => {
                self.schedule(window, cx);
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
        self.schedule(window, cx);
    }

    fn advance_restart(mut self, window: &mut Window, cx: &mut App) {
        let page = self.page.read(cx);
        if self.stage == 2 {
            assert!(page.can_restart_engine(), "owned Servo has not been reaped");
            assert_eq!(page.content_surface(), ContentSurface::Unavailable);
            if !page.restart_focus.is_focused(window) {
                // Reach the real button through the existing keyboard focus path.
                assert!(
                    self.restart_tabs < 8,
                    "restart button is not reachable by Tab"
                );
                self.restart_tabs += 1;
                let tab = gpui::Keystroke::parse("tab").unwrap();
                window.dispatch_keystroke(tab.clone(), cx);
                window.dispatch_event(
                    gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: tab }),
                    cx,
                );
                window.refresh();
                self.schedule(window, cx);
                return;
            }
            assert!(self.restart_tabs > 0);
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
            assert_eq!(
                self.page.read(cx).content_surface(),
                ContentSurface::AwaitingFrame
            );
            assert_eq!(
                self.page.read(cx).stock_tab_activity(),
                Some(sidebar::TabActivity::Waiting)
            );
            self.stage = 3;
        } else {
            let previous = self.previous_route.expect("retired original stream");
            let at_start = page.local_address.origin().is_some_and(|url| {
                url.host_str() == Some("127.0.0.1")
                    && url.path() == "/"
                    && page.address == url.as_str()
            });
            let restarted = page.content_surface() == ContentSurface::Live
                && page.tab == previous.binding.tab()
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
                assert_eq!(
                    page.stock_tab_activity(),
                    None,
                    "fresh idle row cannot inherit a disconnected badge"
                );
                println!("Aether: stock tab status followed the retired and restarted Servo route");
                self.passed.set(true);
                window.remove_window();
                return;
            }
        }
        window.refresh();
        self.schedule(window, cx);
    }
}

#[path = "toolbar_smoke/address_queue_audit.rs"]
mod address_queue_audit;

// Drive the production address field inside this example's own hidden window.
async fn check_address_editor(handle: gpui::AnyWindowHandle, cx: &mut gpui::AsyncApp) -> bool {
    use omnibox::clipboard::Fixture;
    const BLOCKED: &str = "https://example.invalid/blocked?case=synthetic";
    if handle
        .update(cx, |_, window, cx| {
            cx.set_global(Fixture::default());
            window.resize(size(px(840.), px(480.)));
        })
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
            let origin = page.local_address.origin().cloned()?;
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
                16 if page.address != origin.as_str() || page.loading => return None,
                16 => {
                    assert!(web && !address);
                    cx.global_mut::<Fixture>().item =
                        Some(gpui::ClipboardItem::new_string(about.to_string()));
                    "ctrl-v"
                }
                17 => {
                    assert!(web && !address);
                    assert!(page.address_value() == origin.as_str());
                    assert!(cx.global::<Fixture>().reads == 0);
                    "ctrl-c"
                }
                18 => {
                    assert!(cx.global::<Fixture>().writes == 0);
                    "ctrl-l"
                }
                19 => {
                    assert!(address && !web);
                    assert!(!page.address_input.selection(&page.address).is_empty());
                    "ctrl-c"
                }
                20 => {
                    let fixture = cx.global::<Fixture>();
                    let copied = fixture.item.as_ref().and_then(gpui::ClipboardItem::text);
                    assert!(copied.as_deref() == Some(origin.as_str()) && fixture.writes == 1);
                    "end"
                }
                21 => {
                    assert!(page.address_input.selection(&page.address).is_empty());
                    "ctrl-c"
                }
                22 => {
                    let fixture = cx.global_mut::<Fixture>();
                    assert!(fixture.writes == 1);
                    fixture.item = Some(gpui::ClipboardItem::new_string("two\nlines".into()));
                    "ctrl-v"
                }
                23 => {
                    assert!(page.address_value() == origin.as_str());
                    let fixture = cx.global_mut::<Fixture>();
                    assert!(fixture.reads == 1);
                    fixture.item = Some(gpui::ClipboardItem::new_string(about.to_string()));
                    "ctrl-alt-v"
                }
                24 => {
                    assert!(page.address_value() == origin.as_str());
                    assert!(cx.global::<Fixture>().reads == 1);
                    "ctrl-l"
                }
                25 => "ctrl-v",
                26 => {
                    assert_eq!(
                        (cx.global::<Fixture>().reads, cx.global::<Fixture>().writes),
                        (2, 1)
                    );
                    assert!(address && page.address_value() == about.as_str());
                    assert!(page.address == origin.as_str() && !page.loading);
                    "enter"
                }
                27 if page.address != about.as_str()
                    || !page.page_title.starts_with("О проекте")
                    || page.loading =>
                {
                    return None;
                }
                27 => "ctrl-l",
                28 => "text",
                29 | 30 => {
                    assert!(address && !web && page.address_value() == BLOCKED);
                    assert_eq!(page.address, about.as_str());
                    "enter"
                }
                31 => {
                    assert!(address && !web && page.address_value() == BLOCKED);
                    assert_eq!(page.address, about.as_str());
                    println!("Aether: local-only address policy rejection and unavailable stream distinguished");
                    println!("Aether: isolated address clipboard, focus and explicit Enter passed");
                    return Some(true);
                }
                _ => return Some(false),
            };
            let mut keystroke = gpui::Keystroke::parse(key).unwrap();
            if key == "text" {
                keystroke.key_char = Some(if stage == 28 {
                    BLOCKED.into()
                } else {
                    origin.join("aoutx").unwrap().to_string()
                });
            }
            // Intercept the whole dispatch. Only a measured resize caused by
            // the policy notice may be handed back to the real host below.
            let disconnected = (stage == 30).then(|| {
                entity.update(cx, |page, _| page.input.take().expect("retain the owned live sender"))
            });
            let observed = matches!(stage, 25 | 29).then(|| {
                let (send, receive) = std::sync::mpsc::sync_channel(2);
                entity.update(cx, |page, _| {
                    let route = StreamRoute {
                        binding: page.registry.for_tab(page.tab).expect("bound local tab"),
                        epoch: page.registry.engine_epoch(),
                    };
                    let live = page.input.replace(send).expect("connected local host");
                    (live, receive, route, page.last_size.get())
                })
            });
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
                cx,
            );
            if let Some((live, receive, route, before)) = observed {
                let page = entity.read(cx);
                assert!(route.current(&page.registry, page.tab));
                let area = page.bounds.get().size;
                let after = SurfaceMeasurement::from_logical(
                    area.width.into(), area.height.into(), window.scale_factor(),
                ).expect("current measured WebContent").key();
                assert_eq!(after, page.last_size.get());
                let resize = address_queue_audit::inspect(before, after, stage == 29, &receive)
                    .unwrap_or_else(|reason| panic!("address FIFO audit, stage {stage}: {reason}"));
                if let Some(resize) = resize {
                    assert!(live.try_send(resize).is_ok(), "live host refused measured resize");
                }
                entity.update(cx, |page, cx| {
                    assert!(page.input.replace(live).is_some());
                    cx.notify();
                });
            }
            if let Some(sender) = disconnected {
                entity.update(cx, |page, _| assert!(page.input.replace(sender).is_none()));
            }
            if matches!(stage, 29 | 30) {
                let page = entity.read(cx);
                assert!(page.address_focus.is_focused(window));
                assert_eq!(page.address_value(), BLOCKED);
                assert_eq!(page.address, about.as_str());
                assert_eq!(page.status, if stage == 29 {
                    AddressQueueError::Policy.status()
                } else {
                    AddressQueueError::Disconnected.status()
                });
            }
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

// Send production input events to a hidden real GPUI window with a live local Servo page.
async fn check_command_palette(handle: gpui::AnyWindowHandle, cx: &mut gpui::AsyncApp) -> bool {
    if handle
        .update(cx, |_, window, _| window.resize(size(px(420.), px(480.))))
        .is_err()
    {
        return false;
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut stage = 0;
    let mut initial = None;
    while Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
        let result = handle.update(cx, |view, window, cx| {
            window.draw(cx).clear(cx);
            let entity = view.downcast::<StartPage>().unwrap();
            let page = entity.read(cx);
            if page.content_surface() != ContentSurface::Live || page.loading {
                return None;
            }
            let viewport = window.viewport_size();
            if viewport.width < px(300.) || viewport.width > px(550.) {
                return None;
            }
            let open = page.command_palette.is_open();
            let focused = page.command_palette.has_focus(window);
            let web = page.focus.is_focused(window);
            let address = page.address_focus.is_focused(window);
            let (key, text) = match stage {
                0 => ("escape", None),
                1 => {
                    assert!(web && !open);
                    initial = Some((page.address.clone(), page.bounds.get()));
                    ("ctrl-alt-shift-p", None)
                }
                2 => {
                    assert!(web && !open, "AltGr chord opened the palette");
                    ("ctrl-shift-p", None)
                }
                3 => {
                    assert!(open && focused && !web && !address);
                    assert_eq!(page.bounds.get(), initial.as_ref().unwrap().1);
                    ("tab", None)
                }
                4 => {
                    assert!(open && focused && !web && !address);
                    ("ctrl-w", None)
                }
                5 => {
                    assert!(open && focused && !page.closed);
                    assert_eq!(page.address, initial.as_ref().unwrap().0);
                    ("text", Some("нет такой команды"))
                }
                6 => ("enter", None),
                7 => {
                    assert!(open && focused, "no-match Enter executed a command");
                    ("escape", None)
                }
                8 => {
                    assert!(!open && web && !page.closed);
                    assert_eq!(page.address, initial.as_ref().unwrap().0);
                    assert_eq!(page.page_zoom, 100);
                    ("ctrl-shift-p", None)
                }
                9 => {
                    assert!(open && focused);
                    ("text", Some("МАСШТАБ увел"))
                }
                10 => ("enter", None),
                11 if page.page_zoom != 110 => return None,
                11 => {
                    assert!(!open && web && !page.closed);
                    ("ctrl-shift-p", None)
                }
                12 => {
                    assert!(open && focused);
                    ("text", Some("масштаб"))
                }
                13 => ("up", None),
                14 => ("enter", None),
                15 if page.page_zoom != 100 => return None,
                15 => {
                    assert!(!open && web && !page.closed);
                    ("ctrl-shift-p", None)
                }
                16 => {
                    assert!(open && focused);
                    // The click is over WebContent but outside the dialog.
                    let position = gpui::point(viewport.width / 2., viewport.height - px(16.));
                    assert!(page.bounds.get().contains(&position));
                    let (probe, received) = std::sync::mpsc::sync_channel(8);
                    let original = entity.update(cx, |page, _| page.input.replace(probe));
                    window.dispatch_event(
                        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                            button: gpui::MouseButton::Left,
                            position,
                            modifiers: gpui::Modifiers::default(),
                            click_count: 1,
                            first_mouse: false,
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                            button: gpui::MouseButton::Left,
                            position,
                            modifiers: gpui::Modifiers::default(),
                            click_count: 1,
                        }),
                        cx,
                    );
                    entity.update(cx, |page, _| {
                        page.input = original;
                    });
                    assert!(
                        !received
                            .try_iter()
                            .any(|event| matches!(event, Control::Pointer(..))),
                        "a backdrop click leaked to Servo"
                    );
                    stage += 1;
                    return None;
                }
                _ => {
                    assert!(!open && web && !page.closed);
                    assert_eq!(page.address, initial.as_ref().unwrap().0);
                    return Some(true);
                }
            };
            let mut keystroke = gpui::Keystroke::parse(key).unwrap();
            if let Some(text) = text {
                keystroke.key_char = Some(text.into());
            }
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(
                gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
                cx,
            );
            stage += 1;
            None
        });
        match result {
            Ok(Some(passed)) => return passed,
            Ok(None) => {}
            Err(error) => {
                eprintln!("Command palette smoke could not update its window: {error}");
                return false;
            }
        }
    }
    eprintln!("Command palette smoke timed out at stage {stage}");
    false
}

#[path = "toolbar_smoke/palette_history.rs"]
mod palette_history;
#[path = "toolbar_smoke/restore_history.rs"]
mod restore_history;

// Real stock-only UI coverage: traverse actual focus stops and use the same
// address field, history shortcuts and retained-tab actions as the browser.
fn history_press(
    window: &mut Window,
    cx: &mut App,
    key: &'static str,
    data: Option<String>,
) -> bool {
    let mut keystroke = gpui::Keystroke::parse(key).unwrap();
    if let Some(text) = data {
        keystroke.key_char = Some(text);
    }
    let gpui_handled = window.dispatch_keystroke(keystroke.clone(), cx);
    window.dispatch_event(
        gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke }),
        cx,
    );
    gpui_handled
}

fn history_tab_stops(window: &mut Window, cx: &mut App, address: &FocusHandle) -> Option<usize> {
    window.focus(address, cx);
    (1..=16).find(|_| {
        history_press(window, cx, "tab", None);
        address.is_focused(window)
    })
}

// The history capture is attached to the live AE01 route, not merely to
// Load(Complete) and an image of any age or size.
fn history_capture_viewport(
    page: &StartPage,
    scale: f32,
    after_image: Option<gpui::ImageId>,
) -> Option<[u32; 4]> {
    let route = StreamRoute {
        binding: page.registry.for_tab(page.tab)?,
        epoch: page.registry.engine_epoch(),
    };
    if page.content_surface() != ContentSurface::Live || !route.current(&page.registry, page.tab) {
        return None;
    }
    let frame = page.frame.as_ref()?;
    if after_image.is_some_and(|previous| frame.id.0 <= previous.0) {
        return None;
    }
    let bounds = page.bounds.get();
    // Exactly the same extent rounding as the regular Resize dispatch.
    let physical = |value| (f32::from(value) * scale).round();
    let x = physical(bounds.origin.x);
    let y = physical(bounds.origin.y);
    let width = physical(bounds.size.width);
    let height = physical(bounds.size.height);
    if ![x, y].into_iter().all(|v| (0. ..=4096.).contains(&v))
        || ![width, height]
            .into_iter()
            .all(|v| (1. ..=4096.).contains(&v))
    {
        return None;
    }
    let (width, height) = (width as u32, height as u32);
    let frame_size = frame.size(0);
    if (u32::from(frame_size.width), u32::from(frame_size.height)) != (width, height)
        || page.last_size.get() != (width, height, scale.to_bits())
    {
        return None;
    }
    Some([x as u32, y as u32, width, height])
}

// Optional test-only handoff. The callback announces a matching frame, not
// a GPU fence: the X11 observer must still confirm the actual page pixels.
fn history_capture_ready(
    directory: Option<&std::path::Path>,
    label: &'static str,
    scheduled: &mut Option<[u32; 4]>,
    page: &StartPage,
    after_image: Option<gpui::ImageId>,
    window: &mut Window,
) -> std::io::Result<bool> {
    let Some(directory) = directory else {
        return Ok(true);
    };
    if !window.is_visible() || (label == "about-10" && after_image.is_none()) {
        return Ok(false);
    }
    let Some(viewport) = history_capture_viewport(page, window.scale_factor(), after_image) else {
        return Ok(false);
    };
    if scheduled.is_some_and(|original| original != viewport) {
        return Err(std::io::Error::other(
            "owned history viewport changed during capture",
        ));
    }
    match std::fs::read(directory.join(format!("{label}.ack"))) {
        Ok(receipt) if receipt == b"captured\n" => return Ok(scheduled.is_some()),
        Ok(_) => {
            return Err(std::io::Error::other(
                "invalid owned-window capture receipt",
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if scheduled.is_none() {
        let marker = directory.join(format!("{label}.ready"));
        let [x, y, width, height] = viewport;
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |_, _| {
                use std::io::Write;
                let pending = marker.with_extension("pending");
                let result = std::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&pending)
                    .and_then(|mut file| writeln!(file, "ready {x} {y} {width} {height}"))
                    .and_then(|()| std::fs::rename(pending, marker));
                if result.is_err() {
                    eprintln!("History controls smoke couldn't publish the window capture marker");
                }
            });
            window.refresh();
        });
        *scheduled = Some(viewport);
        window.refresh();
    }
    Ok(false)
}

struct StockBackObservation {
    origin_present: bool,
    address: &'static str,
    history: &'static str,
    loading: bool,
    frame_present: bool,
    frame_advanced: bool,
    focus: &'static str,
    window_active: bool,
    route: &'static str,
}

#[derive(Default)]
struct StockBackWait {
    gpui_handled: Option<bool>,
    image_before_back: Option<gpui::ImageId>,
    last: Option<StockBackObservation>,
}

impl StockBackWait {
    fn observe(
        &mut self,
        page: &StartPage,
        window: &Window,
        cx: &App,
        retained: Option<StreamRoute>,
    ) {
        let origin = page.local_address.origin();
        let address = match origin {
            Some(origin) if page.address == origin.as_str() => "start",
            Some(origin)
                if origin
                    .join("about")
                    .is_ok_and(|url| page.address == url.as_str()) =>
            {
                "about"
            }
            _ => "other",
        };
        let history = match page.history {
            HistoryAvailability::Unknown => "unknown",
            HistoryAvailability::Snapshot { back, forward } => match (back, forward) {
                (false, false) => "00",
                (false, true) => "01",
                (true, false) => "10",
                (true, true) => "11",
            },
        };
        let focus = if page.focus.is_focused(window) {
            "web"
        } else if page.address_focus.is_focused(window) {
            "address"
        } else if window.focused(cx).is_some() {
            "other"
        } else {
            "none"
        };
        let route = match (page.registry.for_tab(page.tab), retained) {
            (None, _) => "absent",
            (Some(_), None) => "present",
            (Some(_), Some(route)) if route.current(&page.registry, page.tab) => "same",
            (Some(_), Some(_)) => "changed",
        };
        let frame = page.frame.as_ref().map(|frame| frame.id);
        self.last = Some(StockBackObservation {
            origin_present: origin.is_some(),
            address,
            history,
            loading: page.loading,
            frame_present: frame.is_some(),
            // Newer GPUI image only; not a Servo navigation or rendering acknowledgement.
            frame_advanced: self
                .image_before_back
                .zip(frame)
                .is_some_and(|(before, after)| after.0 > before.0),
            focus,
            window_active: window.is_window_active(),
            route,
        });
    }

    fn report_timeout(&self) {
        let gpui_handled = self.gpui_handled;
        if let Some(StockBackObservation {
            origin_present,
            address,
            history,
            loading,
            frame_present,
            frame_advanced,
            focus,
            window_active,
            route,
        }) = &self.last
        {
            eprintln!(
                "Stock history Back stage 6: gpui_handled={gpui_handled:?} (not enqueue/ACK), \
                 origin_present={origin_present}, address={address}, history={history}, loading={loading}, \
                 frame_present={frame_present}, frame_advanced={frame_advanced}, focus={focus}, \
                 window_active={window_active}, route={route}"
            );
        } else {
            eprintln!(
                "Stock history Back stage 6: gpui_handled={gpui_handled:?} (not enqueue/ACK), last_sample=none"
            );
        }
    }
}

async fn check_history_controls(handle: gpui::AnyWindowHandle, cx: &mut gpui::AsyncApp) -> bool {
    let stock = |back, forward| HistoryAvailability::Snapshot { back, forward };
    let deadline = Instant::now() + Duration::from_secs(22);
    let mut stage = 0;
    let mut empty_tab_stops = None;
    let mut retained = None;
    let capture_dir =
        std::env::var_os("AETHER_OWN_WINDOW_CAPTURE_DIR").map(std::path::PathBuf::from);
    let mut capture_scheduled = [None; 2];
    let mut image_before_about = None;
    let mut back_wait = StockBackWait::default();
    while Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
        let result = handle.update(cx, |view, window, cx| {
            window.draw(cx).clear(cx);
            let entity = view.downcast::<StartPage>().unwrap();
            let page = entity.read(cx);
            if stage == 10 {
                return (page.restart_ready
                    && page.input.is_none()
                    && page.frame.is_none()
                    && page.registry.for_tab(page.tab).is_none())
                .then_some(true);
            }
            if stage == 6 {
                // Capture an observation even when the unchanged early gates will wait.
                back_wait.observe(page, window, cx, retained);
            }
            let origin = page.local_address.origin()?;
            let about = origin.join("about").expect("built-in About path");
            if page.loading || page.frame.is_none() {
                return None;
            }
            if let Some(route) = retained {
                assert!(StreamRoute::current(route, &page.registry, page.tab));
            }
            let key = match stage {
                0 if page.address == origin.as_str() && page.history == stock(false, false) => {
                    match history_capture_ready(
                        capture_dir.as_deref(),
                        "start-00",
                        &mut capture_scheduled[0],
                        page,
                        None,
                        window,
                    ) {
                        Ok(true) => {}
                        Ok(false) => return None,
                        Err(_) => return Some(false),
                    }
                    let address = page.address_focus.clone();
                    retained = Some(StreamRoute {
                        binding: page.registry.for_tab(page.tab).expect("live stock stream"),
                        epoch: page.registry.engine_epoch(),
                    });
                    empty_tab_stops = Some(
                        history_tab_stops(window, cx, &address).expect("basic toolbar focus cycle"),
                    );
                    "escape"
                }
                1 if page.focus.is_focused(window) => {
                    // Neither disabled history shortcut moves away from the start page.
                    history_press(window, cx, "alt-left", None);
                    history_press(window, cx, "alt-right", None);
                    "ctrl-l"
                }
                2 if page.address_focus.is_focused(window)
                    && page.address == origin.as_str()
                    && page.history == stock(false, false) =>
                {
                    history_press(window, cx, "text", Some(about.to_string()));
                    stage += 1;
                    return None;
                }
                3 if page.address_value() == about.as_str() => {
                    if capture_dir.is_some() {
                        image_before_about = page.frame.as_ref().map(|frame| frame.id);
                    }
                    "enter"
                }
                4 if page.address == about.as_str() && page.history == stock(true, false) => {
                    match history_capture_ready(
                        capture_dir.as_deref(),
                        "about-10",
                        &mut capture_scheduled[1],
                        page,
                        image_before_about,
                        window,
                    ) {
                        Ok(true) => {}
                        Ok(false) => return None,
                        Err(_) => return Some(false),
                    }
                    let address = page.address_focus.clone();
                    assert_eq!(
                        history_tab_stops(window, cx, &address),
                        empty_tab_stops.map(|n| n + 1)
                    );
                    "escape"
                }
                5 if page.focus.is_focused(window) => {
                    back_wait.image_before_back = page.frame.as_ref().map(|frame| frame.id);
                    "alt-left"
                }
                6 if page.address == origin.as_str() && page.history == stock(false, true) => {
                    let address = page.address_focus.clone();
                    assert_eq!(
                        history_tab_stops(window, cx, &address),
                        empty_tab_stops.map(|n| n + 1)
                    );
                    "ctrl-w"
                }
                7 if page.closed && page.history == stock(false, true) => "ctrl-shift-t",
                8 if !page.closed
                    && page.focus.is_focused(window)
                    && page.address == origin.as_str()
                    && page.history == stock(false, true) =>
                {
                    "alt-right"
                }
                9 if page.address == about.as_str() && page.history == stock(true, false) => {
                    restore_history::check(
                        &entity,
                        window,
                        cx,
                        retained.expect("live stock stream"),
                    );
                    entity.update(cx, |page, cx| {
                        // Closing the test command pipe uses normal EOF and
                        // waits for the real stop receipt before success.
                        drop(page.input.take());
                        cx.notify();
                    });
                    stage += 1;
                    return None;
                }
                _ => return None,
            };
            let gpui_handled = history_press(window, cx, key, None);
            if stage == 5 {
                back_wait.gpui_handled = Some(gpui_handled);
            }
            stage += 1;
            None
        });
        match result {
            Ok(Some(passed)) => return passed,
            Ok(None) => {}
            Err(error) => {
                eprintln!("History controls smoke could not update its own window: {error}");
                return false;
            }
        }
    }
    if stage == 6 {
        back_wait.report_timeout();
    }
    eprintln!("History controls smoke timed out at stage {stage}");
    false
}

// Observe the focus GPUI assigns at the pointer position, not an injected
// focus change. A later real Tab must find the same clickable row.
fn click_sidebar_probe(
    window: &mut Window,
    cx: &mut App,
    position: Point<Pixels>,
) -> Option<FocusHandle> {
    window.dispatch_event(
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    let button = gpui::MouseButton::Left;
    window.dispatch_event(
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    let row = window.focused(cx);
    window.dispatch_event(
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    row
}

fn check_sidebar_width_keys(
    page: &gpui::Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    side: PreviewSide,
) {
    let (grow, shrink, modified) = match side {
        PreviewSide::Left => ("right", "left", "ctrl-right"),
        PreviewSide::Right => ("left", "right", "ctrl-left"),
    };
    let assert_width = |expected, window: &Window, cx: &App| {
        let (placed, panel) = page
            .read(cx)
            .sidebar_layout(window)
            .expect("expanded sidebar");
        assert_eq!(placed, side);
        assert_eq!(panel.current, expected);
    };
    let initial = sidebar::DEFAULT_WIDTH;
    let changed = initial + sidebar::WIDTH_STEP;
    history_press(window, cx, "ctrl-l", None);
    assert!(page.read(cx).address_focus.is_focused(window));
    history_press(window, cx, grow, None);
    assert_width(initial, window, cx);

    let grip = page.read(cx).sidebar_resize_focus.clone();
    assert!(
        (0..16).any(|_| {
            history_press(window, cx, "tab", None);
            grip.is_focused(window)
        }),
        "Tab must reach the owned sidebar splitter"
    );
    history_press(window, cx, modified, None);
    assert_width(initial, window, cx);
    for (key, expected) in [(grow, changed), (shrink, initial), (grow, changed)] {
        history_press(window, cx, key, None);
        assert_width(expected, window, cx);
        assert!(grip.is_focused(window));
    }
}

async fn check_sidebar(
    handle: gpui::AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    side: PreviewSide,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(22);
    let mut stage = "start";
    let mut retained: Option<StreamRoute> = None;
    let mut row_focus: Option<FocusHandle> = None;
    let mut first_close = None;
    let mut close_hit = None;
    let mut before_resize = None;
    let mut expected_viewport = None;
    let mut pointer_end = None;
    let mut rail_visual = None;
    let mut capture = std::env::var_os("AETHER_SIDEBAR_WIDTH_CAPTURE_DIR").map(|_| {
        startup::capture::WindowCapture::sidebar_width_from_hosted_ci()
            .expect("private hosted sidebar width capture")
    });
    let mut hit = None;
    while Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
        let result = handle.update(cx, |view, window, cx| {
            window.draw(cx).clear(cx);
            let entity = view.downcast::<StartPage>().unwrap();
            let page = entity.read(cx);
            let row = sidebar::single_preview_tab(&page.browser, page.window_id, page.tab);
            let bounds = page.bounds.get();
            let inset = page.viewport.inset;
            let scale = window.scale_factor();
            let start = page.local_address.origin().is_some_and(|origin| {
                page.address == origin.as_str() && page.page_title == "Aether" && !page.loading
            });
            if let Some(route) = retained {
                assert!(
                    route.current(&page.registry, page.tab),
                    "retained AE01 route"
                );
            }
            match stage {
                "start" if start && history_capture_viewport(page, scale, None).is_some() => {
                    let (placed, panel) = page.sidebar_layout(window).expect("expanded sidebar");
                    assert_eq!(placed, side);
                    assert_eq!(panel.current, sidebar::DEFAULT_WIDTH);
                    assert_eq!(row, Some(page.tab));
                    assert_eq!(
                        page.history,
                        HistoryAvailability::Snapshot {
                            back: false,
                            forward: false
                        },
                        "ordinary stock AE01 history opt-in"
                    );
                    let width = f32::from(window.viewport_size().width);
                    let panel = f32::from(panel.current);
                    let (panel_x, page_x) = match side {
                        PreviewSide::Left => (0., panel),
                        PreviewSide::Right => (width - panel, 0.),
                    };
                    assert!((f32::from(bounds.origin.x) - (page_x + inset)).abs() <= 1.);
                    assert!(
                        (f32::from(bounds.size.width) - (width - panel - 2. * inset)).abs() <= 1.
                    );
                    assert!(bounds.size.width >= px(f32::from(sidebar::MIN_PAGE_WIDTH)));
                    retained = Some(StreamRoute {
                        binding: page.registry.for_tab(page.tab).expect("live stock stream"),
                        epoch: page.registry.engine_epoch(),
                    });
                    // Center of the first row: sidebar header, spacing and row padding.
                    let row_point =
                        gpui::point(px(panel_x + 48.), bounds.origin.y + px(55. - inset));
                    assert!(page.viewport.pointer(bounds, row_point, scale).is_none());
                    hit = Some(row_point);
                    close_hit = Some(gpui::point(px(panel_x + panel - 25.), row_point.y));
                    first_close = Some(page.sidebar_close_focus.clone());
                    history_press(window, cx, "ctrl-l", None);
                    stage = "click";
                }
                "click" => {
                    let address = page.address_focus.clone();
                    let web = page.focus.clone();
                    assert!(address.is_focused(window));
                    let clicked = click_sidebar_probe(window, cx, hit.expect("row hit point"))
                        .expect("GPUI focused the clicked row");
                    assert!(clicked != address && clicked != web && web.is_focused(window));
                    row_focus = Some(clicked);
                    history_press(window, cx, "ctrl-l", None);
                    stage = "tab";
                }
                "tab" => {
                    assert!(page.address_focus.is_focused(window));
                    let row = row_focus.as_ref().expect("clicked row focus");
                    assert!(
                        (0..16).any(|_| {
                            history_press(window, cx, "tab", None);
                            row.is_focused(window)
                        }),
                        "Tab must reach the same clickable row"
                    );
                    stage = "enter";
                }
                "enter" => {
                    let web = page.focus.clone();
                    assert!(row_focus.as_ref().unwrap().is_focused(window));
                    tab_context_smoke::keyboard_and_pointer(
                        &entity,
                        window,
                        cx,
                        hit.expect("row hit point"),
                    );
                    history_press(window, cx, "enter", None);
                    assert!(web.is_focused(window), "Enter returns focus to WebContent");
                    let close = first_close.as_ref().unwrap();
                    if side == PreviewSide::Left {
                        let clicked = click_sidebar_probe(window, cx, close_hit.unwrap());
                        assert_eq!(clicked.as_ref(), Some(close), "real row close button");
                    } else {
                        assert!(
                            (0..16).any(|_| {
                                history_press(window, cx, "tab", None);
                                close.is_focused(window)
                            }),
                            "Tab must reach the row close button"
                        );
                        history_press(window, cx, "space", None);
                    }
                    stage = "closed";
                }
                "closed" => {
                    assert!(page.closed && row.is_none());
                    assert_eq!(page.content_surface(), ContentSurface::Closed);
                    let address = page.address_focus.clone();
                    let old_row = row_focus.as_ref().unwrap();
                    assert!(address.is_focused(window));
                    assert!(
                        (0..16).any(|_| {
                            history_press(window, cx, "tab", None);
                            assert!(!old_row.is_focused(window), "closed row remains a Tab stop");
                            assert!(!first_close.as_ref().unwrap().is_focused(window));
                            address.is_focused(window)
                        }),
                        "closed toolbar focus cycle"
                    );
                    history_press(window, cx, "ctrl-shift-t", None);
                    stage = "restored";
                }
                "restored" if start && history_capture_viewport(page, scale, None).is_some() => {
                    assert!(!page.closed);
                    assert_eq!(row, Some(page.tab));
                    assert!(page.sidebar_layout(window).is_some());
                    let old_close = first_close.as_ref().unwrap();
                    assert_ne!(old_close, &page.sidebar_close_focus);
                    let route = retained.expect("same retained route");
                    assert!(
                        !page.can_close_sidebar_tab(old_close, route, window),
                        "stale action may not close a restored opening with the same binding"
                    );
                    assert!(page.can_close_sidebar_tab(&page.sidebar_close_focus, route, window));
                    let web = page.focus.clone();
                    let address = page.address_focus.clone();
                    before_resize = page.frame.as_ref().map(|frame| frame.id);
                    history_press(window, cx, "ctrl-l", None);
                    assert!(address.is_focused(window));
                    if side == PreviewSide::Right {
                        // An inert point along the true left edge of the page,
                        // outside the Start card and far from the right row.
                        let page_hit = bounds.origin + gpui::point(px(16.), px(32.));
                        let clicked = click_sidebar_probe(window, cx, page_hit);
                        assert_eq!(clicked, Some(web.clone()));
                        assert!(web.is_focused(window), "the page keeps its local hitbox");
                        history_press(window, cx, "ctrl-l", None);
                        assert!(address.is_focused(window));
                    }
                    let clicked =
                        click_sidebar_probe(window, cx, hit.expect("restored row hit point"))
                            .expect("restored row is clickable");
                    assert!(clicked != address && clicked != web && web.is_focused(window));
                    expected_viewport = Some(window.viewport_size());
                    check_sidebar_width_keys(&entity, window, cx, side);
                    stage = "keyboard-width";
                }
                "keyboard-width"
                    if history_capture_viewport(page, scale, before_resize).is_some() =>
                {
                    assert!(start && page.sidebar_resize_focus.is_focused(window));
                    let (_, panel) = page.sidebar_layout(window).expect("adjusted sidebar");
                    assert_eq!(panel.current, sidebar::DEFAULT_WIDTH + sidebar::WIDTH_STEP);
                    let width = f32::from(window.viewport_size().width);
                    let pane = f32::from(panel.current);
                    let (page_x, grip_x) = match side {
                        PreviewSide::Left => (pane, pane - 4.),
                        PreviewSide::Right => (0., width - pane + 4.),
                    };
                    assert!((f32::from(bounds.origin.x) - (page_x + inset)).abs() <= 1.);
                    assert!(
                        (f32::from(bounds.size.width) - (width - pane - 2. * inset)).abs() <= 1.
                    );
                    assert!(bounds.size.width >= px(f32::from(sidebar::MIN_PAGE_WIDTH)));
                    assert!(
                        page.viewport
                            .pointer(
                                bounds,
                                gpui::point(px(grip_x), bounds.origin.y + px(32.)),
                                scale
                            )
                            .is_none(),
                        "the splitter never overlaps WebContent input"
                    );
                    if let Some(capture) = &mut capture
                        && !capture
                            .sidebar_width_checkpoint(side, window, panel.current, grip_x)
                            .expect("same-window sidebar width capture acknowledgement")
                    {
                        return None;
                    }
                    before_resize = page.frame.as_ref().map(|frame| frame.id);
                    window.resize(size(px(480.), px(480.)));
                    stage = "narrow";
                }
                "narrow"
                    if window.viewport_size().width <= px(500.)
                        && page.address_focus.is_focused(window)
                        && history_capture_viewport(page, scale, before_resize).is_some() =>
                {
                    assert!(start && !page.closed);
                    assert_eq!(
                        row,
                        Some(page.tab),
                        "hiding chrome must not close the live tab"
                    );
                    assert!(page.sidebar_layout(window).is_none());
                    let width = f32::from(window.viewport_size().width);
                    assert!((f32::from(bounds.origin.x) - inset).abs() <= 1.);
                    assert!((f32::from(bounds.size.width) - (width - 2. * inset)).abs() <= 1.);
                    before_resize = page.frame.as_ref().map(|frame| frame.id);
                    window.resize(expected_viewport.expect("original expanded viewport"));
                    stage = "wide-return";
                }
                "wide-return"
                    if window.viewport_size().width > px(500.)
                        && history_capture_viewport(page, scale, before_resize).is_some() =>
                {
                    assert!(start && page.address_focus.is_focused(window));
                    assert!(!page.sidebar_resize_focus.is_focused(window));
                    let (placed, panel) = page.sidebar_layout(window).expect("restored sidebar");
                    assert_eq!(placed, side);
                    assert_eq!(panel.current, sidebar::DEFAULT_WIDTH + sidebar::WIDTH_STEP);
                    println!(
                        "Aether: stock {side:?} sidebar arrow resize and restored width passed"
                    );
                    if capture.is_none() {
                        sidebar_rail::check(
                            &entity,
                            window,
                            cx,
                            side,
                            retained.expect("owned AE01 route"),
                        );
                        tab_context_smoke::close_and_reopen(&entity, window, cx);
                        return Some(true);
                    }
                    before_resize = page.frame.as_ref().map(|frame| frame.id);
                    pointer_end = Some(sidebar_pointer::begin(&entity, window, cx, side));
                    stage = "pointer-frame";
                }
                "pointer-frame"
                    if history_capture_viewport(page, scale, before_resize).is_some() =>
                {
                    assert!(start, "drag may not navigate the owned page");
                    sidebar_pointer::finish(&entity, window, cx, pointer_end.expect("drag point"));
                    stage = "pointer-capture";
                }
                "pointer-capture" => {
                    let (placed, panel) = page
                        .sidebar_layout(window)
                        .expect("pointer-resized sidebar");
                    assert_eq!(placed, side);
                    assert!(start && panel.current == sidebar::MAX_WIDTH);
                    assert!(page.sidebar_resize_focus.is_focused(window));
                    if !capture
                        .as_mut()
                        .expect("private hosted pointer capture")
                        .sidebar_drag_checkpoint(
                            side,
                            window,
                            panel.current,
                            sidebar_pointer::grip_x(side, panel.current, window),
                        )
                        .expect("same-window pointer capture acknowledgement")
                    {
                        return None;
                    }
                    before_resize = page.frame.as_ref().map(|frame| frame.id);
                    rail_visual = Some(sidebar_rail::VisualCheck::collapse(
                        &entity,
                        window,
                        cx,
                        side,
                        retained.expect("owned AE01 route"),
                    ));
                    stage = "rail-capture";
                }
                "rail-capture" => {
                    let viewport = history_capture_viewport(page, scale, before_resize);
                    let rail = rail_visual.as_mut().expect("owned rail");
                    if !rail.observe_paint(page, scale, viewport) {
                        return None;
                    }
                    assert!(start, "rail may not navigate the owned page");
                    let (toggle_y, page_width) = rail.collapsed(&entity, window, cx);
                    if !capture
                        .as_mut()
                        .expect("private hosted rail capture")
                        .sidebar_rail_checkpoint(side, window, toggle_y, page_width)
                        .expect("same-window rail capture acknowledgement")
                    {
                        return None;
                    }
                    before_resize = page.frame.as_ref().map(|frame| frame.id);
                    history_press(window, cx, "enter", None);
                    stage = "rail-restored";
                }
                "rail-restored"
                    if history_capture_viewport(page, scale, before_resize).is_some() =>
                {
                    assert!(start, "expansion may not navigate the owned page");
                    rail_visual
                        .as_ref()
                        .expect("owned rail")
                        .restored(&entity, window, cx);
                    println!(
                        "Aether: stock {side:?} 56px rail capture and expanded width restored"
                    );
                    return Some(true);
                }
                _ => {}
            }
            None
        });
        match result {
            Ok(Some(passed)) => return passed,
            Ok(None) => {}
            Err(_) => {
                eprintln!("Stock {side:?} sidebar smoke lost its own window at {stage}");
                return false;
            }
        }
    }
    eprintln!("Stock {side:?} sidebar smoke timed out at {stage}");
    false
}

#[path = "toolbar_smoke/address_pointer.rs"]
mod address_pointer_smoke;
#[path = "toolbar_smoke/address_selection.rs"]
mod address_selection;

fn main() {
    if startup::try_run() {
        return;
    }
    let mut args = std::env::args_os().skip(1).peekable();
    // A bare example still exercises the generic toolbar, not the sidebar.
    let sidebar_preview = if args.peek().is_none() {
        None
    } else {
        match PreviewSide::from_args(args)
            .expect("choose exactly one side for a stock sidebar probe")
        {
            Some(PreviewSide::Left) => {
                // This fixture's left-mode argument only selects the test. It
                // exercises the side chosen by the real launcher's empty argv.
                let stock = PreviewSide::from_args(std::iter::empty::<&std::ffi::OsStr>())
                    .expect("the stock launch takes no side arguments");
                assert_eq!(stock, Some(PreviewSide::Left));
                stock
            }
            explicit => explicit,
        }
    };
    let sidebar_active = sidebar_preview.is_some();
    let history_controls = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--history-controls");
    if history_controls || sidebar_active {
        assert_eq!(
            std::env::args_os().skip(1).count(),
            1,
            "stock chrome probes are separate smoke modes"
        );
        assert!(
            std::env::var_os("AETHER_ENGINE_HOST").is_none()
                && std::env::var_os("AETHER_WEBVIEW").is_none(),
            "stock chrome probes require the built default host, not an override"
        );
    }
    if palette_history::try_run() {
        return;
    }
    if appearance_focus::try_run() {
        return;
    }
    let command_palette = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--command-palette");
    let edit_address = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--edit-address");
    let close_after_frame = std::env::args()
        .skip(1)
        .any(|arg| arg == "--close-after-frame");
    let restart_after_disconnect = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--restart-after-disconnect");
    let hidden_restart = !edit_address
        && !command_palette
        && restart_after_disconnect
        && std::env::args_os().skip(1).any(|arg| arg == "--hidden");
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
    let host = if history_controls || sidebar_active {
        EngineLaunch {
            executable: host,
            report_history: true,
        }
    } else {
        host.into()
    };
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    let address_passed = passed.clone();
    let palette_passed = passed.clone();
    let history_passed = passed.clone();
    let sidebar_passed = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let options = if sidebar_active {
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(960.), px(640.)),
                    cx,
                ))),
                ..WindowOptions::default()
            }
        } else if edit_address || command_palette || hidden_restart {
            WindowOptions {
                show: false,
                focus: false,
                ..WindowOptions::default()
            }
        } else {
            WindowOptions::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            if hidden_restart {
                window.resize(size(px(840.), px(480.)));
            }
            window.set_window_title("Aether • Keyboard smoke");
            let page = cx.new(|cx| {
                let mut page = StartPage::new(TabId::new(1).unwrap(), host, window, cx);
                page.sidebar_preview = sidebar_preview;
                page
            });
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
            if !edit_address && !command_palette && !history_controls && !sidebar_active {
                KeyboardProbe {
                    page: page.clone(),
                    stage: 0,
                    close_after_frame,
                    disconnect_after_frame,
                    restart_after_disconnect,
                    hidden_restart,
                    previous_route: None,
                    restart_tabs: 0,
                    title_reset_requested,
                    deadline: Instant::now() + Duration::from_secs(10),
                    passed: finished,
                }
                .schedule(window, cx);
            }
            page
        });
        cx.spawn(async move |cx| match open.await {
            Ok(handle) if let Some(side) = sidebar_preview => {
                sidebar_passed.set(check_sidebar(handle.into(), cx, side).await);
                cx.update(|cx| cx.quit());
            }
            Ok(handle) if history_controls => {
                history_passed.set(check_history_controls(handle.into(), cx).await);
                cx.update(|cx| cx.quit());
            }
            Ok(handle) if edit_address => {
                let handle = handle.into();
                address_passed.set(
                    check_address_editor(handle, cx).await
                        && address_selection::check(handle, cx)
                        && address_pointer_smoke::check(handle, cx),
                );
                cx.update(|cx| cx.quit());
            }
            Ok(handle) if command_palette => {
                palette_passed.set(check_command_palette(handle.into(), cx).await);
                cx.update(|cx| cx.quit());
            }
            Ok(_) if hidden_restart => {}
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                eprintln!("Opening GPUI window failed: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    assert!(passed.get(), "GPUI smoke failed");
    if let Some(side) = sidebar_preview {
        let prefix = if side == PreviewSide::Right {
            "right "
        } else {
            ""
        };
        println!(
            "Aether: stock {prefix}sidebar click, Tab+Enter, retained tab and narrow viewport passed"
        );
    } else if history_controls {
        println!("Aether: stock history controls, Tab stops, and retained navigation passed");
    } else if edit_address {
        println!("Aether: address editing, empty draft, local navigation and focus passed");
    } else if command_palette {
        println!("Aether: command palette search, focus isolation and actual Servo zoom passed");
    } else if restart_after_disconnect {
        println!(
            "Aether: retired page, restart reached by Tab, local start re-opened with a new binding"
        );
    } else if disconnect_after_frame {
        println!("Aether: disconnected Servo view retired");
    } else if close_after_frame {
        println!("Aether: live Servo frame displayed; app close requested");
    } else {
        println!("Aether: keyboard focus, close/restore and zoom passed");
    }
}
