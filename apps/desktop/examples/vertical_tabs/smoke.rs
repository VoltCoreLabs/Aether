//! No screen access: draw and dispatch events inside the example's own hidden window.
use super::Panel;
use gpui::{AnyWindowHandle, AsyncApp, KeyUpEvent, Keystroke, PlatformInput};
use std::time::{Duration, Instant};

pub(super) async fn run(handle: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    // On Windows a hidden native window starts with a 1×1 surface until resized.
    if handle
        .update(cx, |_, window, _| {
            window.resize(gpui::size(gpui::px(840.), gpui::px(420.)));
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
            let size = window.viewport_size();
            if size.width < gpui::px(800.) || size.height < gpui::px(380.) {
                return None;
            }
            window.draw(cx).clear(cx);
            let entity = view.downcast::<Panel>().unwrap();
            if entity.read(cx).disconnected {
                return Some(false);
            }
            let image = entity.read(cx).image.clone()?;
            if stage == 0 {
                for (target, expected) in [(700., 420), (60., 180), (300., 304)] {
                    drag(window, cx, &entity, target, expected);
                }
            } else if stage == 2 {
                drag(window, cx, &entity, 360., 56);
            } else if stage == 4 {
                assert_eq!(entity.read(cx).sidebar.width(), 304);
            } else if stage == 5 {
                check_resize_keys(window, cx, &entity);
            }
            let panel = entity.read(cx);
            assert!(std::sync::Arc::ptr_eq(&image, panel.image.as_ref()?));
            let [a, b] = panel.tabs.order();
            let [first, second] = &panel.focus;
            // Moving focus alone must not select a different document.
            let (expected, compact, focused, key) = match stage {
                0 => (a, false, first, "down"),
                1 => (b, false, second, "ctrl-b"),
                2 => (b, true, second, "ctrl-tab"),
                3 => (a, true, first, "ctrl-b"),
                4 => (a, false, first, "tab"),
                5 => (a, false, second, "enter"),
                6 => (b, false, second, "shift-tab"),
                7 => (b, false, first, "space"),
                8 => (a, false, first, "shift-tab"),
                9 => (a, false, &panel.toggle, "enter"),
                _ => (a, true, &panel.toggle, ""),
            };
            if panel.tabs.selected() != expected
                || panel.sidebar.collapsed != compact
                || !focused.is_focused(window)
            {
                eprintln!("Unexpected tab, rail or focus at stage {stage}");
                return Some(false);
            }
            if key.is_empty() {
                println!(
                    "GPUI: sidebar drag and keys, frames, active tab, keyboard focus and rail verified"
                );
                return Some(true);
            }
            press(window, cx, key);
            stage += 1;
            None
        });
        match result {
            Ok(Some(passed)) => return passed,
            Ok(None) => {}
            Err(error) => {
                eprintln!("Could not test local tabs: {error}");
                return false;
            }
        }
    }
    eprintln!("Timed out at stage {stage}");
    false
}

fn press(window: &mut gpui::Window, cx: &mut gpui::App, key: &'static str) {
    let keystroke = Keystroke::parse(key).unwrap();
    window.dispatch_keystroke(keystroke.clone(), cx);
    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
    window.draw(cx).clear(cx);
}

fn check_resize_keys(window: &mut gpui::Window, cx: &mut gpui::App, entity: &gpui::Entity<Panel>) {
    // The second row currently has focus: its arrows must not resize anything.
    press(window, cx, "right");
    assert_eq!(entity.read(cx).sidebar.width(), 304);
    press(window, cx, "tab");
    assert!(entity.read(cx).splitter.is_focused(window));
    press(window, cx, "right");
    assert_eq!(entity.read(cx).sidebar.width(), 312);
    press(window, cx, "ctrl-left");
    assert_eq!(entity.read(cx).sidebar.width(), 312);
    press(window, cx, "left");
    assert_eq!(entity.read(cx).sidebar.width(), 304);
    drag(window, cx, entity, 700., 420);
    press(window, cx, "right");
    assert_eq!(entity.read(cx).sidebar.width(), 420);
    drag(window, cx, entity, 60., 180);
    press(window, cx, "left");
    assert_eq!(entity.read(cx).sidebar.width(), 180);
    drag(window, cx, entity, 300., 304);
    press(window, cx, "shift-tab");
    assert!(entity.read(cx).focus[1].is_focused(window));
    press(window, cx, "tab");
    press(window, cx, "ctrl-b");
    assert_eq!(entity.read(cx).sidebar.width(), 56);
    assert!(entity.read(cx).focus[0].is_focused(window));
    press(window, cx, "ctrl-b");
    assert_eq!(entity.read(cx).sidebar.width(), 304);
    press(window, cx, "tab");
}

fn drag(
    window: &mut gpui::Window,
    cx: &mut gpui::App,
    entity: &gpui::Entity<Panel>,
    to: f32,
    expected: u16,
) {
    use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, point, px};

    let from = f32::from(entity.read(cx).sidebar.width()) - 4.;
    let at = |x| point(px(x), px(200.));
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(from),
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            position: at(from),
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    window.draw(cx).clear(cx);
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(to),
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        }),
        cx,
    );
    window.draw(cx).clear(cx);
    assert_eq!(entity.read(cx).sidebar.width(), expected, "while dragging");
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            position: at(to),
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }),
        cx,
    );
    window.draw(cx).clear(cx);
    assert_eq!(entity.read(cx).sidebar.width(), expected, "after release");
    assert!(entity.read(cx).grab_offset.is_none());
}

pub(super) fn check_columns(root: gpui::Div, width: u16) -> gpui::Div {
    root.on_children_prepainted(move |items, _, _| {
        let [panel, content] = items.as_slice() else {
            panic!("expected panel and page")
        };
        assert!((f32::from(panel.size.width) - f32::from(width)).abs() <= 1.);
        assert!(content.origin.x >= panel.origin.x + panel.size.width);
    })
}

pub(super) fn check_rows(rows: gpui::Div, height: u16, gap: u16) -> gpui::Div {
    rows.on_children_prepainted(move |items, _, _| {
        let [first, second] = items.as_slice() else {
            panic!("expected two rows")
        };
        for row in items.iter() {
            assert!((f32::from(row.size.height) - f32::from(height)).abs() <= 1.);
        }
        let distance = second.origin.y - first.origin.y - first.size.height;
        assert!((f32::from(distance) - f32::from(gap)).abs() <= 1.);
    })
}
