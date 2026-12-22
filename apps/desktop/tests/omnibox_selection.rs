use aether::omnibox::{EditKey::*, Editor};

#[test]
fn shift_arrows_extend_shrink_and_cross_a_fixed_grapheme_anchor() {
    for cluster in ["e\u{301}", "👩‍💻", "🇺🇳"] {
        let text = format!("A{cluster}Z");
        let mut editor = Editor::default();
        editor.edit(&text, Home);
        editor.edit(&text, Right);
        editor.edit(&text, SelectRight);
        assert_eq!(editor.selected_text(&text), Some(cluster));
        assert_eq!(editor.selection_head(&text), 1 + cluster.len());
        editor.edit(&text, SelectRight);
        assert_eq!(editor.selection(&text), 1..text.len());
        editor.edit(&text, SelectLeft);
        assert_eq!(editor.selected_text(&text), Some(cluster));
        editor.edit(&text, SelectLeft);
        assert_eq!(editor.selection(&text), 1..1);
        editor.edit(&text, SelectLeft);
        assert_eq!(editor.selected_text(&text), Some("A"));
        assert_eq!(editor.selection_head(&text), 0);
        editor.edit(&text, SelectRight);
        assert_eq!(editor.selection(&text), 1..1);
    }
}

#[test]
fn home_end_keep_the_anchor_and_edits_replace_only_the_range() {
    let text = "домен/часть";
    let mut editor = Editor::default();
    editor.edit(text, Home);
    for _ in "домен/".chars() {
        editor.edit(text, Right);
    }
    editor.edit(text, SelectHome);
    assert_eq!(editor.selected_text(text), Some("домен/"));
    assert_eq!(editor.selection_head(text), 0);
    editor.edit(text, SelectEnd);
    assert_eq!(editor.selected_text(text), Some("часть"));
    assert_eq!(editor.selection_head(text), text.len());
    assert!(!editor.paste_text(text, "две\nстроки"));
    assert_eq!(editor.selected_text(text), Some("часть"));
    assert!(editor.paste_text(text, "новая"));
    assert_eq!(editor.value(text), "домен/новая");
    assert!(editor.selection(text).is_empty());
    editor.edit(text, SelectLeft);
    editor.insert(text, "я!");
    assert_eq!(editor.value(text), "домен/новая!");
    editor.edit(text, SelectHome);
    editor.edit(text, Delete);
    assert_eq!(editor.value(text), "");
    editor.cancel();
    assert_eq!(editor.value(text), text);
}

#[test]
fn plain_arrows_collapse_to_the_nearest_edge_and_updated_text_stays_safe() {
    let mut editor = Editor::default();
    let text = "A👩‍💻Z";
    editor.edit(text, Left);
    editor.edit(text, SelectLeft);
    let mid = 1 + "👩‍💻".len();
    assert_eq!(editor.selection(text), 1..mid);
    editor.edit(text, Right);
    assert_eq!(editor.selection(text), mid..mid);
    editor.edit(text, SelectLeft);
    editor.edit(text, Left);
    assert_eq!(editor.selection(text), 1..1);
    editor.edit(text, SelectEnd);
    assert_eq!(editor.selected_text(text), Some("👩‍💻Z"));
    // A changed confirmed value may join graphemes or shorten the string.
    assert_eq!(editor.selected_text("e\u{301}"), Some("e\u{301}"));
    assert_eq!(editor.selection(""), 0..0);
}
