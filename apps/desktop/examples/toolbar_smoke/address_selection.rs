use super::*;
use omnibox::clipboard::Fixture;

fn key(window: &mut Window, cx: &mut App, name: &'static str, text: Option<String>) {
    window.draw(cx).clear(cx);
    let mut key = gpui::Keystroke::parse(name).unwrap();
    if let Some(text) = text {
        key.key_char = Some(text);
    }
    window.dispatch_keystroke(key.clone(), cx);
    window.dispatch_event(
        gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke: key }),
        cx,
    );
}

// Continue the existing hidden-window smoke after navigation to a real local
// page. All clipboard reads/writes below belong to this isolated process.
pub(super) fn check(handle: gpui::AnyWindowHandle, cx: &mut gpui::AsyncApp) -> bool {
    handle
        .update(cx, |view, window, cx| {
            let entity = view.downcast::<StartPage>().unwrap();
            let confirmed = entity.read(cx).address.clone();
            assert!(!confirmed.is_empty());
            cx.set_global(Fixture::default());
            key(window, cx, "ctrl-l", None);
            let prefix = format!("{}/👩‍💻", "длинный-адрес".repeat(12));
            let suffix = "e\u{301}Z";
            key(window, cx, "text", Some(format!("{prefix}{suffix}")));
            key(window, cx, "shift-left", None);
            key(window, cx, "shift-left", None);
            let page = entity.read(cx);
            assert!(page.address_focus.is_focused(window));
            assert_eq!(page.address_input.selected_text(&confirmed), Some(suffix));
            assert_eq!(page.address_input.selection_head(&confirmed), prefix.len());
            key(window, cx, "ctrl-c", None);
            let clipboard = cx.global::<Fixture>();
            assert_eq!(clipboard.writes, 1);
            assert_eq!(
                clipboard
                    .item
                    .as_ref()
                    .and_then(gpui::ClipboardItem::text)
                    .as_deref(),
                Some(suffix)
            );

            key(window, cx, "shift-right", None);
            let page = entity.read(cx);
            assert_eq!(page.address_input.selected_text(&confirmed), Some("Z"));
            cx.global_mut::<Fixture>().item = Some(gpui::ClipboardItem::new_string("!".into()));
            key(window, cx, "ctrl-v", None);
            let replaced = format!("{prefix}e\u{301}!");
            assert_eq!(entity.read(cx).address_value(), replaced);
            assert_eq!(cx.global::<Fixture>().reads, 1);
            key(window, cx, "shift-home", None);
            let page = entity.read(cx);
            assert_eq!(
                page.address_input.selected_text(&confirmed),
                Some(replaced.as_str())
            );
            assert_eq!(page.address_input.selection_head(&confirmed), 0);
            key(window, cx, "shift-end", None);
            let page = entity.read(cx);
            assert!(page.address_input.selection(&confirmed).is_empty());
            assert_eq!(
                page.address_input.selection_head(&confirmed),
                replaced.len()
            );
            key(window, cx, "escape", None);
            let page = entity.read(cx);
            assert!(page.focus.is_focused(window));
            assert_eq!(page.address, confirmed);
            assert_eq!(page.address_value(), confirmed);
            println!("Aether: partial address selection, copy, replace and cancel passed");
        })
        .is_ok()
}
