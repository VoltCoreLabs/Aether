//! No screen access: draw and dispatch keys inside the example's own hidden window.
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
            let panel = entity.read(cx);
            if panel.disconnected {
                return Some(false);
            }
            panel.image.as_ref()?;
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
                println!("GPUI: frames, active tab, keyboard focus and rail verified");
                return Some(true);
            }
            let keystroke = Keystroke::parse(key).unwrap();
            window.dispatch_keystroke(keystroke.clone(), cx);
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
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
