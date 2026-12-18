//! Check the real stock sidebar in the already-owned native preview.
use super::{
    App, Control, PreviewSide, StartPage, StreamRoute, Window, history_press, px, sidebar,
};
use gpui::{Entity, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput};

fn press(window: &mut Window, cx: &mut App, key: &str, held: bool) -> bool {
    window
        .dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse(key).unwrap(),
                is_held: held,
                prefer_character_input: false,
            }),
            cx,
        )
        .default_prevented
}

fn release(window: &mut Window, cx: &mut App, key: &str) -> bool {
    window
        .dispatch_event(
            PlatformInput::KeyUp(KeyUpEvent {
                keystroke: Keystroke::parse(key).unwrap(),
            }),
            cx,
        )
        .default_prevented
}

fn assert_width(
    entity: &Entity<StartPage>,
    window: &Window,
    cx: &App,
    side: PreviewSide,
    expected: u16,
) {
    let page = entity.read(cx);
    let (placed, panel) = page.sidebar_presentation(window).expect("owned sidebar");
    assert_eq!((placed, panel.width()), (side, expected));
    let width = f32::from(window.viewport_size().width);
    let panel_width = f32::from(expected);
    let inset = page.viewport.inset;
    let bounds = page.bounds.get();
    let page_x = match side {
        PreviewSide::Left => panel_width,
        PreviewSide::Right => 0.,
    };
    assert!((f32::from(bounds.origin.x) - page_x - inset).abs() <= 1.);
    assert!((f32::from(bounds.size.width) - (width - panel_width - 2. * inset)).abs() <= 1.);
    assert!(bounds.size.width >= px(f32::from(sidebar::MIN_PAGE_WIDTH)));
}

pub(super) fn check(
    entity: &Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    side: PreviewSide,
    route: StreamRoute,
) {
    let page = entity.read(cx);
    let (_, before) = page
        .sidebar_layout(window)
        .expect("restored expanded layout");
    let owner = window.window_handle().window_id();
    let tab = page.tab;
    let owning_window = page.window_id;
    let splitter = page.sidebar_resize_focus.clone();
    let toggle = page.sidebar_toggle_focus.clone();
    let web = page.focus.clone();

    assert!((0..16).any(|_| {
        history_press(window, cx, "tab", None);
        splitter.is_focused(window)
    }));
    assert!(!press(window, cx, "ctrl-alt-b", false));
    assert!(!release(window, cx, "b"));
    assert_width(entity, window, cx, side, before.current);
    assert!(press(window, cx, "ctrl-b", false));
    // The release might arrive after Control was released. It still belongs
    // to this chord, but a later unrelated release does not.
    assert!(press(window, cx, "ctrl-b", true));
    assert!(release(window, cx, "b"));
    assert!(!release(window, cx, "b"));
    window.draw(cx).clear(cx);
    assert_width(entity, window, cx, side, sidebar::RAIL_WIDTH);
    assert!(toggle.is_focused(window) && !splitter.is_focused(window));

    history_press(window, cx, "ctrl-l", None);
    assert!((0..16).any(|_| {
        history_press(window, cx, "tab", None);
        toggle.is_focused(window)
    }));
    history_press(window, cx, "enter", None);
    window.draw(cx).clear(cx);
    assert_width(entity, window, cx, side, before.current);
    assert!(splitter.is_focused(window));

    history_press(window, cx, "ctrl-l", None);
    history_press(window, cx, "escape", None);
    assert!(web.is_focused(window));
    for expected in [sidebar::RAIL_WIDTH, before.current] {
        // Observe only the synchronous chord, never replace the live host nor
        // intercept the layout's ordinary Resize after the next draw.
        let (observe, commands) = std::sync::mpsc::sync_channel::<Control>(8);
        let live = entity
            .update(cx, |page, _| page.input.replace(observe))
            .expect("same live sender");
        assert!(press(window, cx, "ctrl-b", false));
        assert!(release(window, cx, "ctrl-b"));
        assert!(
            entity
                .update(cx, |page, _| page.input.replace(live))
                .is_some()
        );
        assert!(
            commands.try_iter().next().is_none(),
            "sidebar chord leaked to the page"
        );
        assert!(
            web.is_focused(window),
            "focus outside the sidebar must not move"
        );
        window.draw(cx).clear(cx);
        assert_width(entity, window, cx, side, expected);
        let page = entity.read(cx);
        assert!(
            window.window_handle().window_id() == owner
                && page.window_id == owning_window
                && page.tab == tab
                && route.current(&page.registry, tab)
                && sidebar::single_preview_tab(&page.browser, owning_window, tab) == Some(tab)
        );
    }
    println!(
        "Aether: stock {side:?} sidebar 56px rail, Ctrl+B ownership and focus restoration passed"
    );
}
