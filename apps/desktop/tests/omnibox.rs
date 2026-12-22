use aether::omnibox::{Error, Intent, parse};
use url::Url;
#[test]
fn normalizes_address_and_keeps_origin() {
    for (raw, expected) in [
        (" Example.org/a b ", "https://example.org/a%20b"),
        ("localhost:8080", "https://localhost:8080/"),
        ("[::1]:8000", "https://[::1]:8000/"),
        ("HTTP://Example.org", "http://example.org/"),
        ("b\u{fc}cher.de", "https://xn--bcher-kva.de/"),
    ] {
        assert_eq!(
            parse(raw),
            Ok(Intent::Navigate(Url::parse(expected).unwrap()))
        );
    }
}
#[test]
fn search_is_encoded_once() {
    let Intent::Search(q) = parse("  tea & C++ #1  ").unwrap() else {
        panic!()
    };
    let url = q
        .url(Url::parse("https://example.org/search?lang=de").unwrap())
        .unwrap();
    assert_eq!(
        url.as_str(),
        "https://example.org/search?lang=de&q=tea+%26+C%2B%2B+%231"
    );
}
#[test]
fn rejects_special_schemes_and_ambiguous_input() {
    assert_eq!(parse("  "), Err(Error::Empty));
    for raw in [
        "javascript:alert(1)",
        "data:text/plain,x",
        "file:///tmp/x",
        "mailto:user@example.org",
        "https://user:pass@example.org",
        "//internal/path",
        "http://",
        "example.org:99999",
        "a\nb",
        "/private/path",
        "user@example.org",
    ] {
        assert!(parse(raw).is_err(), "{raw}");
    }
}

#[test]
fn pointer_endpoint_preserves_graphemes_direction_and_unsubmitted_text() {
    use aether::omnibox::{EditKey, Editor};
    let text = "a👩🏽‍💻e\u{301}z";
    let emoji = 1.."a👩🏽‍💻".len();
    let accent_end = text.len() - 1;
    let mut editor = Editor::default();
    editor.point_at(text, emoji.start + 2, false);
    assert_eq!(editor.selection(text), 1..1);
    editor.point_at(text, accent_end, true);
    assert_eq!(editor.selected_text(text), Some("👩🏽‍💻e\u{301}"));
    editor.point_at(text, 0, true);
    assert_eq!(editor.selected_text(text), Some("a"));
    assert_eq!(editor.selection_head(text), 0);
    editor.point_at(text, usize::MAX, false);
    assert_eq!(editor.selection(text), text.len()..text.len());
    // Pointing did not manufacture a draft from the old confirmation.
    assert_eq!(editor.value("next confirmation"), "next confirmation");
    editor.edit(text, EditKey::Home);
    editor.point_at(text, emoji.end, true);
    editor.insert(text, "Q");
    assert_eq!(editor.value(text), "Qe\u{301}z");
    editor.cancel();
    assert_eq!(editor.value(text), text);
}
