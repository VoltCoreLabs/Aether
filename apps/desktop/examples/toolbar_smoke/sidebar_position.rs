//! Exercise the real “View” switch in the same native stock window and tab.
use super::*;

fn press(window: &mut Window, cx: &mut App, key: &'static str) {
    history_press(window, cx, key, None);
    window.draw(cx).clear(cx);
}

pub(super) fn exercise(
    entity: &gpui::Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    original: PreviewSide,
) {
    let other = match original {
        PreviewSide::Left => PreviewSide::Right,
        PreviewSide::Right => PreviewSide::Left,
    };
    let p = entity.read(cx);
    let home = p.address.clone();
    let tab = p.tab;
    let opening = p.sidebar_close_focus.clone();
    let route = p.sidebar_close_route().expect("owned stock binding");
    let owner = window.window_handle().window_id();
    let trigger = p.appearance.trigger.clone();
    let themes = p.appearance.themes.trigger.clone();
    let expanded = p.sidebar_layout(window).unwrap().1.current;
    press(window, cx, "ctrl-l");
    history_press(window, cx, "x", Some("x".into()));
    let typed = entity.read(cx).address_value().to_owned();
    assert_ne!(
        typed, home,
        "the native editor must have a real unsubmitted draft"
    );
    let selection = entity.read(cx).address_input.selection(&home);

    window.focus(&trigger, cx);
    press(window, cx, "enter");
    assert!((0..8).any(|_| {
        press(window, cx, "tab");
        themes.is_focused(window)
    }));
    press(window, cx, "tab");
    let switch = entity.read(cx).appearance.sidebar.focus.clone();
    assert!(switch.is_focused(window));
    let old_click = entity.read(cx).appearance.sidebar.command(original);
    for width in [expanded, sidebar::RAIL_WIDTH] {
        if width == sidebar::RAIL_WIDTH {
            press(window, cx, "ctrl-b");
            assert!(switch.is_focused(window));
        }
        let well = entity.read(cx).bounds.get();
        let image = entity.read(cx).frame.clone().expect("existing page frame");
        for (side, key) in [(other, "space"), (original, "enter")] {
            // Isolate only this synchronous switch; settle the preceding opening/rail's
            // legitimate Resize first. Mirroring X should send no renderer input or resize.
            let (audit, controls) = std::sync::mpsc::sync_channel(4);
            let sender = entity.update(cx, |p, _| p.input.replace(audit)).unwrap();
            press(window, cx, key);
            let audit = entity.update(cx, |p, _| p.input.replace(sender)).unwrap();
            assert!(matches!(
                controls.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Empty)
            ));
            drop(audit);
            // Includes left→right→left: matching the original side alone is not ownership.
            entity.update(cx, |p, cx| old_click.apply(p, cx));
            let p = entity.read(cx);
            assert_eq!(
                p.sidebar_preview,
                Some(side),
                "View must switch the real sidebar"
            );
            super::sidebar_rail::assert_width(entity, window, cx, side, width);
            assert_eq!(p.bounds.get().size, well.size);
            assert_eq!(p.bounds.get().origin.y, well.origin.y);
            assert_eq!(p.bounds.get().origin.x == well.origin.x, side == original);
            assert!(p.appearance.expanded && switch.is_focused(window));
            assert_eq!(window.window_handle().window_id(), owner);
            assert_eq!(p.tab, tab);
            assert_eq!(p.sidebar_close_focus, opening);
            assert!(route.current(&p.registry, tab));
            assert_eq!(p.content_surface(), ContentSurface::Live);
            assert!(Arc::ptr_eq(p.frame.as_ref().unwrap(), &image));
            assert_eq!(p.address, home);
            assert_eq!(p.address_value(), typed);
            assert_eq!(p.address_input.selection(&p.address), selection);
        }
    }
    press(window, cx, "ctrl-b");
    // A held splitter owns its coordinate system, never move it under the pointer.
    entity.update(cx, |p, cx| {
        let (width, inset) = p.sidebar_window_budget(window);
        let fresh = p.appearance.sidebar.command(original);
        assert!(
            p.sidebar_grab
                .begin(p.sidebar_width, original, 32., width, inset)
        );
        fresh.apply(p, cx);
        assert_eq!(p.sidebar_preview, Some(original));
        assert!(p.sidebar_grab.finish());
    });
    let old_opening = entity.read(cx).appearance.sidebar.command(original);
    press(window, cx, "escape");
    press(window, cx, "enter");
    entity.update(cx, |p, cx| old_opening.apply(p, cx));
    assert_eq!(entity.read(cx).sidebar_preview, Some(original));
    press(window, cx, "escape");
    assert!(!entity.read(cx).appearance.expanded && trigger.is_focused(window));
    super::sidebar_rail::assert_width(entity, window, cx, original, expanded);
    // Return the previous draft/focus state to the surrounding stock fixture.
    press(window, cx, "ctrl-l");
    press(window, cx, "escape");
    assert_eq!(entity.read(cx).address_value(), home);
    println!(
        "Aether: stock {original:?} sidebar moved in View without retiring the tab, rail, focus or draft"
    );
}
