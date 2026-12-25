//! Pointer events in the existing address smoke's own hidden window and isolated clipboard.
use super::*;

fn click(window: &mut Window, cx: &mut App, position: Point<Pixels>, shift: bool) {
    let modifiers = if shift {
        gpui::Modifiers::shift()
    } else {
        gpui::Modifiers::default()
    };
    let button = gpui::MouseButton::Left;
    window.dispatch_event(
        gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            modifiers,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
            position,
            button,
            click_count: 1,
            modifiers,
            ..Default::default()
        }),
        cx,
    );
    window.dispatch_event(
        gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
            position,
            button,
            click_count: 1,
            modifiers,
        }),
        cx,
    );
    window.draw(cx).clear(cx);
}

fn layout(entity: &gpui::Entity<StartPage>, cx: &App) -> address_pointer::Painted {
    entity
        .read(cx)
        .address_line
        .borrow()
        .as_ref()
        .expect("painted address")
        .clone()
}

// Pick an actual rendered point inside a known grapheme; never assume a font's
// advance, scale, line origin, toolbar width, or number of emoji glyphs.
fn inside(
    line: &address_pointer::Painted,
    start: usize,
    end: usize,
    fraction: f32,
) -> Point<Pixels> {
    let a = line.line.x_for_index(start);
    let b = line.line.x_for_index(end);
    assert!(b > a);
    let pos = gpui::point(
        line.origin.x + a + (b - a) * fraction,
        line.bounds.center().y,
    );
    assert!(
        line.bounds.contains(&pos),
        "synthetic glyph {start}..{end} at {pos:?} beyond {bounds:?}",
        bounds = line.bounds
    );
    pos
}

pub(super) fn check(handle: gpui::AnyWindowHandle, cx: &mut gpui::AsyncApp) -> bool {
    use omnibox::clipboard::Fixture;
    handle.update(cx, |view, window, cx| {
        let entity = view.downcast::<StartPage>().unwrap();
        let confirmed = entity.read(cx).address.clone();
        let before = (cx.global::<Fixture>().reads, cx.global::<Fixture>().writes);
        let prefix = format!("{}/", "широкий-iWWW-".repeat(12));
        let emoji = "👩🏽‍💻";
        let accent = "e\u{301}";
        let text = format!("{prefix}{emoji}{accent}Z");
        let p = prefix.len();
        let e = p + emoji.len();
        let a = e + accent.len();
        history_press(window, cx, "ctrl-l", None);
        history_press(window, cx, "text", Some(text.clone()));
        window.draw(cx).clear(cx);
        let line = layout(&entity, cx);
        assert!(line.origin.x < line.bounds.left(), "long draft must really be scrolled");
        let (audit, controls) = std::sync::mpsc::sync_channel(8);
        let live = entity.update(cx, |page, _| page.input.replace(audit)).unwrap();
        click(window, cx, inside(&line, p, e, 0.1), false);
        assert_eq!(entity.read(cx).address_input.selection(&confirmed), p..p);
        assert_eq!(layout(&entity,cx).origin.x, line.origin.x, "clicking an already visible caret must not scroll the line");
        click(window, cx, inside(&layout(&entity,cx), e, a, 0.9), true);
        assert_eq!(entity.read(cx).address_input.selected_text(&confirmed), Some("👩🏽‍💻e\u{301}"));
        click(window, cx, inside(&layout(&entity,cx), p-1, p, 0.1), true);
        assert_eq!(entity.read(cx).address_input.selected_text(&confirmed), Some("/"));
        assert_eq!(entity.read(cx).address_input.selection_head(&confirmed), p-1);
        click(window, cx, inside(&layout(&entity,cx), a, text.len(), 0.9), false);
        assert_eq!(entity.read(cx).address_input.selection(&confirmed), text.len()..text.len());
        assert!(matches!(controls.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
        entity.update(cx, |page, _| page.input = Some(live));
        let web = entity.read(cx).focus.clone();
        window.focus(&web, cx);
        window.draw(cx).clear(cx);
        let clipped = layout(&entity,cx);
        assert!(clipped.visible < text.len() && clipped.line.text.ends_with('…'));
        let point = inside(&clipped, clipped.visible, clipped.line.len(), 0.6);
        click(window, cx, point, false);
        let page = entity.read(cx);
        assert!(page.address_focus.is_focused(window));
        assert_eq!(page.address_input.selection_head(&confirmed), clipped.visible);
        assert_eq!(page.address_value(), text);
        assert_eq!(page.address, confirmed);
        assert_eq!((cx.global::<Fixture>().reads,cx.global::<Fixture>().writes),before);
        history_press(window,cx,"escape",None);
        window.draw(cx).clear(cx);
        assert_eq!(entity.read(cx).address_value(), confirmed);
        assert!(clipped.index(&confirmed, point.x).is_none(), "retired geometry must not edit another value");
        println!("Aether: stock address pointer grapheme placement, Shift reversal, scroll and ellipsis passed");
    }).is_ok()
}
