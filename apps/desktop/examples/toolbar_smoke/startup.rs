//! Drive the actual browser toolbar on its own hidden native window.
use super::{
    App, ContentSurface, EngineLaunch, HistoryAvailability, StartPage, StreamRoute, TabId, Window,
    bind_chrome_keys, history_press, toolbar,
};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, FocusHandle, MouseButton, MouseDownEvent,
    MouseUpEvent, PlatformInput, WindowBounds, WindowOptions, point, px, size,
};
use render_bridge::control::Control;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

#[path = "startup_fixture.rs"]
mod fixture;

const PASSED: &str = "Aether: first-frame toolbar focus and AE01 input gates passed";
const STOCK_SHAPED_HISTORY: HistoryAvailability = HistoryAvailability::Snapshot {
    back: true,
    forward: true,
};

pub(super) fn try_run() -> bool {
    if std::env::args_os()
        .skip(1)
        .eq(["--stream", "--history-availability"])
    {
        fixture::serve(&mut std::io::stdin().lock(), &mut std::io::stdout().lock())
            .expect("local AE01 toolbar fixture");
        return true;
    }
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.iter().any(|arg| arg == "--startup-toolbar-navigation") {
        return false;
    }
    assert_eq!(args.len(), 1, "the native startup probe is its own mode");
    assert!(
        std::env::var_os("AETHER_ENGINE_HOST").is_none()
            && std::env::var_os("AETHER_WEBVIEW").is_none(),
        "the startup probe only accepts its own fixture child"
    );

    let host = EngineLaunch {
        executable: std::env::current_exe().expect("owned toolbar smoke executable"),
        report_history: true,
    };
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        let options = WindowOptions {
            show: false,
            focus: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(840.), px(480.)),
                cx,
            ))),
            ..WindowOptions::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            cx.new(|cx| StartPage::new(TabId::new(1).unwrap(), host, window, cx))
        });
        cx.spawn(async move |cx| {
            match open.await {
                Ok(handle) => finished.set(check(handle.into(), cx).await),
                Err(error) => eprintln!("Opening own startup toolbar window failed: {error}"),
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(passed.get(), "native first-frame toolbar smoke failed");
    println!("{PASSED}");
    true
}

#[derive(Debug, PartialEq, Eq)]
enum Stage {
    WaitingForHeld,
    CheckingHeld,
    WaitingForFrame,
    CheckingReady,
    Reaping,
}

fn toolbar_stops(
    window: &mut Window,
    cx: &mut App,
    address: &FocusHandle,
    web: &FocusHandle,
) -> Option<Vec<Option<FocusHandle>>> {
    window.focus(address, cx);
    let mut toolbar = Vec::new();
    for _ in 0..16 {
        history_press(window, cx, "tab", None);
        if !web.is_focused(window) {
            toolbar.push(window.focused(cx));
        }
        if address.is_focused(window) {
            return Some(toolbar);
        }
    }
    None
}

struct PointerAudit<'a> {
    sender: &'a SyncSender<Control>,
    tab_focus: [Option<&'a FocusHandle>; 3],
}

fn click_navigation_strip(
    window: &mut Window,
    cx: &mut App,
    width: f32,
    height: f32,
    audit: Option<PointerAudit<'_>>,
) {
    for (index, column) in [0., 1., 2.].into_iter().enumerate() {
        let position = point(px(8. + width / 2. + column * (width + 4.)), px(height / 2.));
        let before = audit.as_ref().and_then(|_| window.focused(cx));
        let down = window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        let at_down = audit.as_ref().and_then(|_| window.focused(cx));
        let up = window.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }),
            cx,
        );
        if let Some(audit) = &audit {
            let target = fixture::POINTER_TARGETS[index];
            let after = window.focused(cx);
            let expected = audit.tab_focus[index];
            println!(
                "Aether startup toolbar ready pointer {target}: logical_point={position:?} \
                 tab_focus={expected:?} before={before:?} down={at_down:?} up={after:?} \
                 matches_tab_on_down={} down_default_prevented={} up_default_prevented={}",
                expected.is_some_and(|handle| at_down.as_ref() == Some(handle)),
                down.default_prevented,
                up.default_prevented,
            );
            // FIFO observation only: the same next click is dispatched without
            // waiting for an acknowledgement or retrying any input.
            audit
                .sender
                .try_send(Control::Text(fixture::POINTER_FENCES[index]))
                .expect("ready pointer FIFO fence");
        }
    }
}

fn probe_wait_reasons(window: &Window) {
    let Some(update) = window.debug_a11y_tree_json() else {
        println!("Aether startup toolbar: AX unavailable (no native adapter tree update)");
        return;
    };
    for reason in [
        "Назад недоступно: страница ещё не отображается",
        "Вперёд недоступно: страница ещё не отображается",
        "Обновить страницу нельзя: страница ещё не отображается",
    ] {
        assert!(
            update.contains(&format!("\"label\": \"{reason}\"")),
            "native GPUI AccessKit update lacked the wait reason: {reason}"
        );
    }
    println!("Aether startup toolbar: three wait labels found in the real GPUI AccessKit update");
}

async fn check(handle: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    let deadline = Instant::now() + Duration::from_secs(22);
    let mut stage = Stage::WaitingForHeld;
    let mut route: Option<StreamRoute> = None;
    let mut held_stops = None;
    while Instant::now() < deadline {
        cx.background_executor()
            .timer(Duration::from_millis(32))
            .await;
        let result = handle.update(cx, |view, window, cx| {
            window.draw(cx).clear(cx);
            let entity = view.downcast::<StartPage>().unwrap();
            let page = entity.read(cx);
            if stage == Stage::Reaping {
                return (page.restart_ready && page.input.is_none()
                    && page.frame.is_none() && page.registry.for_tab(page.tab).is_none())
                    .then_some(true);
            }
            if let Some(original) = route
                && !original.current(&page.registry, page.tab)
            {
                eprintln!("The fixture stream retired early; stage={stage:?}");
                return Some(false);
            }
            match stage {
                Stage::WaitingForHeld if page.page_title == fixture::HOLDING
                    && page.history == STOCK_SHAPED_HISTORY =>
                {
                    assert!(page.content_surface() == ContentSurface::AwaitingFrame && page.frame.is_none());
                    let sender = page.input.as_ref().expect("live waiting stream").clone();
                    route = Some(StreamRoute {
                        binding: page.registry.for_tab(page.tab).expect("waiting route binding"),
                        epoch: page.registry.engine_epoch(),
                    });
                    let (address, web) = (page.address_focus.clone(), page.focus.clone());
                    let metrics = page.toolbar_density.metrics();
                    probe_wait_reasons(window);
                    held_stops = Some(toolbar_stops(window, cx, &address, &web)
                        .expect("waiting toolbar Tab cycle").len());
                    click_navigation_strip(window, cx, metrics.button, metrics.height, None);
                    for key in ["ctrl-r", "f5", "alt-left", "alt-right"] {
                        history_press(window, cx, key, None);
                    }
                    // Ordered behind real input through the same bounded FIFO.
                    sender.try_send(Control::Text(fixture::PRE_AUDIT)).expect("held FIFO audit");
                    stage = Stage::CheckingHeld;
                }
                Stage::CheckingHeld if page.page_title == fixture::PRE_OK => {
                    assert!(page.content_surface() == ContentSurface::AwaitingFrame && page.frame.is_none());
                    println!("Aether startup toolbar: no Back/Forward/Reload from held-frame input");
                    page.input.as_ref().expect("same waiting stream")
                        .try_send(Control::Text(fixture::RELEASE)).expect("explicit frame release");
                    stage = Stage::WaitingForFrame;
                }
                Stage::WaitingForFrame if page.page_title == fixture::LIVE
                    && page.content_surface() == ContentSurface::Live =>
                {
                    assert!(page.frame.is_some() && page.history == STOCK_SHAPED_HISTORY);
                    let sender = page.input.as_ref().expect("same ready stream").clone();
                    let (address, web) = (page.address_focus.clone(), page.focus.clone());
                    let metrics = page.toolbar_density.metrics();
                    let stops = toolbar_stops(window, cx, &address, &web).expect("ready toolbar Tab cycle");
                    assert_eq!(
                        Some(stops.len()),
                        held_stops.map(|held| held + 3),
                        "exactly the three navigation stops must reappear with the first frame"
                    );
                    // Navigation buttons precede the address field in the drawn
                    // toolbar. Reuse the actual forward Tab walk already made.
                    let [.., back, forward, reload, _] = stops.as_slice() else {
                        panic!("ready toolbar Tab cycle did not contain the navigation strip");
                    };
                    println!(
                        "Aether startup toolbar ready viewport={:?} scale={} visible={} active={} \
                         (logical viewport, not measured button bounds)",
                        window.viewport_size(), window.scale_factor(),
                        window.is_visible(), window.is_window_active(),
                    );
                    click_navigation_strip(window, cx, metrics.button, metrics.height, Some(PointerAudit {
                        sender: &sender,
                        tab_focus: [back.as_ref(), forward.as_ref(), reload.as_ref()],
                    }));
                    window.focus(&web, cx);
                    assert!(web.is_focused(window));
                    sender.try_send(Control::Text(fixture::BEGIN_SHORTCUTS))
                        .expect("ready pointer/shortcut FIFO boundary");
                    for key in ["ctrl-r", "f5", "alt-left", "alt-right"] {
                        history_press(window, cx, key, None);
                    }
                    sender.try_send(Control::Text(fixture::POST_AUDIT)).expect("ready FIFO audit");
                    stage = Stage::CheckingReady;
                }
                Stage::CheckingReady if page.page_title == fixture::POST_OK => {
                    println!("Aether startup toolbar: ready clicks and shortcuts reached the same binding");
                    entity.update(cx, |page, cx| {
                        drop(page.input.take());
                        cx.notify();
                    });
                    stage = Stage::Reaping;
                }
                _ => {}
            }
            None
        });
        match result {
            Ok(Some(passed)) => return passed,
            Ok(None) => {}
            Err(error) => {
                eprintln!("Own startup toolbar window update failed: {error}");
                return false;
            }
        }
    }
    eprintln!("Native toolbar startup probe deadline: {stage:?}");
    false
}
