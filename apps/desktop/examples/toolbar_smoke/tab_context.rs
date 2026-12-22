//! Exercise the stock row's real GPUI event handlers in the existing owned window.
use super::*;

fn aux_click(window: &mut Window, cx: &mut App, position: Point<Pixels>) {
    let button = gpui::MouseButton::Right;
    window.dispatch_event(
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position,
            button,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
}

fn expect_one_reload(
    entity: &gpui::Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    input: impl FnOnce(&mut Window, &mut App),
) {
    // Settle all prior geometry/focus work with the real sender in place.
    window.draw(cx).clear(cx);
    let (observed, controls) = std::sync::mpsc::sync_channel(8);
    let real = entity
        .update(cx, |page, _| page.input.replace(observed))
        .unwrap();
    input(window, cx);
    entity.update(cx, |page, _| page.input = Some(real));
    assert!(matches!(controls.try_recv(), Ok(Control::Reload)));
    assert!(matches!(
        controls.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
}
pub(super) fn keyboard_and_pointer(
    entity: &gpui::Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    row_point: Point<Pixels>,
) {
    let row = entity.read(cx).sidebar_tab_focus.clone();
    let bounds = entity.read(cx).bounds.get();
    assert!(row.is_focused(window));
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    let menu = entity
        .read(cx)
        .tab_context
        .focus()
        .expect("keyboard opened the real row menu");
    assert!(menu.is_focused(window));
    assert_eq!(
        entity.read(cx).bounds.get(),
        bounds,
        "menu must not resize WebContent"
    );
    history_press(window, cx, "escape", None);
    window.draw(cx).clear(cx);
    assert!(entity.read(cx).tab_context.focus().is_none() && row.is_focused(window));

    aux_click(window, cx, row_point);
    window.draw(cx).clear(cx);
    let pointer = entity
        .read(cx)
        .tab_context
        .focus()
        .expect("right click opened the real row menu");
    assert_ne!(
        menu, pointer,
        "a later menu must not reuse an old click target"
    );
    assert!(pointer.is_focused(window));
    expect_one_reload(entity, window, cx, |window, cx| {
        history_press(window, cx, "down", None);
        history_press(window, cx, "up", None);
        history_press(window, cx, "enter", None);
    });
    assert!(entity.read(cx).tab_context.focus().is_none() && row.is_focused(window));
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    let anchor = entity.read(cx).tab_context.row.get().unwrap().bottom_left();
    // The first row (Reload) is below that keyboard anchor; a right rail menu
    // snaps back into the viewport. Keep the point in the actual client area.
    let x = (anchor.x + px(22.)).min(window.viewport_size().width - px(18.));
    expect_one_reload(entity, window, cx, |window, cx| {
        click_sidebar_probe(window, cx, gpui::point(x, anchor.y + px(23.)));
    });
    assert!(entity.read(cx).tab_context.focus().is_none() && row.is_focused(window));
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    expect_one_reload(entity, window, cx, |window, cx| {
        history_press(window, cx, "f5", None);
    });
    assert!(entity.read(cx).tab_context.focus().is_none() && row.is_focused(window));
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    let viewport = window.viewport_size();
    click_sidebar_probe(
        window,
        cx,
        gpui::point(viewport.width - px(3.), viewport.height - px(3.)),
    );
    assert!(entity.read(cx).tab_context.focus().is_none() && row.is_focused(window));
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    history_press(window, cx, "tab", None);
    assert!(entity.read(cx).tab_context.focus().is_none() && !row.is_focused(window));
    window.focus(&row, cx);
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    let before_blur = entity.read(cx).tab_context.focus().unwrap();
    let address = entity.read(cx).address_focus.clone();
    window.focus(&address, cx);
    entity.update(cx, |page, cx| {
        tab_context::invoke(page, &before_blur, tab_context::Item::Close, window, cx)
    });
    window.draw(cx).clear(cx);
    assert!(
        !entity.read(cx).closed
            && entity.read(cx).tab_context.focus().is_none()
            && address.is_focused(window)
    );
    window.focus(&row, cx);
    println!("Aether: stock tab context menu right click, keyboard, exact Reload and focus passed");
}

pub(super) fn close_and_reopen(
    entity: &gpui::Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
) {
    let row = entity.read(cx).sidebar_tab_focus.clone();
    window.focus(&row, cx);
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    let old = entity
        .read(cx)
        .tab_context
        .focus()
        .expect("live menu opening");
    history_press(window, cx, "end", None);
    history_press(window, cx, "enter", None);
    window.draw(cx).clear(cx);
    assert!(entity.read(cx).closed && entity.read(cx).address_focus.is_focused(window));
    history_press(window, cx, "ctrl-shift-t", None);
    window.draw(cx).clear(cx);
    assert!(!entity.read(cx).closed);
    window.focus(&row, cx);
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    let current = entity
        .read(cx)
        .tab_context
        .focus()
        .expect("restored opening has a new menu");
    assert_ne!(old, current);
    entity.update(cx, |page, cx| {
        tab_context::invoke(page, &old, tab_context::Item::Close, window, cx)
    });
    assert!(!entity.read(cx).closed && entity.read(cx).tab_context.focus() == Some(current));
    history_press(window, cx, "escape", None);
    assert!(row.is_focused(window));
    println!("Aether: stock context Close and stale restored-opening click rejected");
}

#[cfg(test)]
fn no_reload_before_frame(entity: &gpui::Entity<StartPage>, window: &mut Window, cx: &mut App) {
    // Deterministically hold the offline fixture's pixels. Its route remains
    // owned, so Close still works; a rendered Reload must no longer dispatch.
    let frame = entity.update(cx, |page, cx| {
        let frame = page.frame.take().unwrap();
        cx.notify();
        frame
    });
    let row = entity.read(cx).sidebar_tab_focus.clone();
    window.draw(cx).clear(cx);
    window.focus(&row, cx);
    history_press(window, cx, "shift-f10", None);
    window.draw(cx).clear(cx);
    let menu = entity.read(cx).tab_context.focus().unwrap();
    let (observed, controls) = std::sync::mpsc::sync_channel(4);
    entity.update(cx, |page, cx| {
        let real = page.input.replace(observed).unwrap();
        tab_context::invoke(page, &menu, tab_context::Item::Reload, window, cx);
        assert!(matches!(
            controls.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        page.input = Some(real);
    });
    assert!(menu.is_focused(window));
    history_press(window, cx, "home", None);
    history_press(window, cx, "enter", None);
    assert!(entity.read(cx).closed && entity.read(cx).address_focus.is_focused(window));
    entity.update(cx, |page, cx| {
        page.frame = Some(frame);
        cx.notify();
    });
}

/// This opt-in test is only for local, hidden hit-testing with an explicitly
/// supplied synthetic AE01 pipe peer. It does not replace the two required
/// stock native sidebar/Servo runs above.
#[cfg(test)]
#[test]
#[ignore = "requires an explicitly supplied local synthetic AE01 fixture and a desktop"]
fn hidden_owned_fixture_menu() {
    use std::path::PathBuf;
    let host = PathBuf::from(
        std::env::var_os("AETHER_TEST_TAB_MENU_FIXTURE").expect("explicit local offline AE01 peer"),
    );
    assert!(
        host.is_absolute() && host.is_file(),
        "absolute fixture executable"
    );
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(840.), px(480.)),
                    cx,
                ))),
                show: false,
                focus: false,
                ..WindowOptions::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let mut page = StartPage::new(TabId::new(1).unwrap(), host, window, cx);
                    page.sidebar_preview = Some(PreviewSide::Left);
                    page
                })
            },
        );
        cx.spawn(async move |cx| {
            let handle: gpui::AnyWindowHandle = open.await.expect("own hidden test window").into();
            let deadline = Instant::now() + Duration::from_secs(10);
            handle
                .update(cx, |_, window, _| window.resize(size(px(840.), px(480.))))
                .expect("fixture viewport");
            let mut last_state = None;
            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let done = handle
                    .update(cx, |view, window, cx| {
                        window.draw(cx).clear(cx);
                        let entity = view.downcast::<StartPage>().unwrap();
                        let page = entity.read(cx);
                        let state = (
                            page.content_surface(),
                            window.viewport_size(),
                            page.sidebar_close_route().is_some(),
                            page.tab_context.row.get(),
                        );
                        if last_state.as_ref() != Some(&state) {
                            eprintln!(
                                "owned fixture menu: surface, viewport, opening, row={state:?}"
                            );
                            last_state = Some(state);
                        }
                        if page.content_surface() != ContentSurface::Live {
                            return false;
                        }
                        let Some(bounds) = page.tab_context.row.get() else {
                            return false;
                        };
                        let row = page.sidebar_tab_focus.clone();
                        super::sidebar_position::exercise(&entity, window, cx, PreviewSide::Left);
                        window.focus(&row, cx);
                        keyboard_and_pointer(&entity, window, cx, bounds.center());
                        close_and_reopen(&entity, window, cx);
                        entity.update(cx, |page, cx| {
                            page.sidebar_preview = Some(PreviewSide::Right);
                            cx.notify();
                        });
                        window.draw(cx).clear(cx);
                        let right = entity.read(cx).tab_context.row.get().expect("right row");
                        assert!(right.origin.x > bounds.origin.x);
                        keyboard_and_pointer(&entity, window, cx, right.center());
                        close_and_reopen(&entity, window, cx);
                        no_reload_before_frame(&entity, window, cx);
                        true
                    })
                    .expect("owned window update");
                if done {
                    finished.set(true);
                    break;
                }
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(
        passed.get(),
        "no ready frame/row from the explicitly supplied synthetic peer"
    );
}
