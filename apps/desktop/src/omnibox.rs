//! Edit and parse address text locally. No network requests or remote suggestions.
use std::ops::Range;
use unicode_segmentation::GraphemeCursor;
use url::Url;

const MAX_PASTED_DRAFT_BYTES: usize = 2048;

#[derive(Debug, PartialEq, Eq)]
pub enum Intent {
    Navigate(Url),
    Search(Query),
}
#[derive(Debug, PartialEq, Eq)]
pub struct Query(String);
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Empty,
    Invalid,
    Unsupported,
}

/// Navigation and deletion within the single-line address field.
#[derive(Clone, Copy)]
pub enum EditKey {
    Left,
    Right,
    Home,
    End,
    SelectLeft,
    SelectRight,
    SelectHome,
    SelectEnd,
    Backspace,
    Delete,
}

#[derive(Default)]
enum Caret {
    #[default]
    End,
    At(usize),
    All,
    Range {
        anchor: usize,
        head: usize,
    },
}

impl Caret {
    /// Keep direction, even when the head crosses its original anchor. A new
    /// confirmed string may have different length or grapheme boundaries.
    fn endpoints(&self, text: &str) -> (usize, usize) {
        let snap = |byte| GraphemeSide::Before.snap(text, byte);
        match *self {
            Self::End => (text.len(), text.len()),
            Self::At(byte) => {
                let byte = snap(byte);
                (byte, byte)
            }
            Self::All => (0, text.len()),
            Self::Range { anchor, head } => (snap(anchor), snap(head)),
        }
    }
}

#[derive(Clone, Copy)]
enum GraphemeSide {
    Before,
    After,
}

impl GraphemeSide {
    fn adjacent(self, text: &str, byte: usize) -> usize {
        let mut cursor = GraphemeCursor::new(byte, text.len(), true);
        let (boundary, edge) = match self {
            Self::Before => (cursor.prev_boundary(text, 0), 0),
            Self::After => (cursor.next_boundary(text, 0), text.len()),
        };
        // The entire draft is available, and the cursor starts on a UTF-8 boundary.
        boundary
            .expect("complete UTF-8 address text")
            .unwrap_or(edge)
    }

    fn snap(self, text: &str, byte: usize) -> usize {
        let byte = text.floor_char_boundary(byte.min(text.len()));
        let mut cursor = GraphemeCursor::new(byte, text.len(), true);
        if cursor
            .is_boundary(text, 0)
            .expect("complete UTF-8 address text")
        {
            byte
        } else {
            self.adjacent(text, byte)
        }
    }
}

/// The extended grapheme around a shaped glyph's UTF-8 byte offset.
/// The end of the line yields an empty span.
pub fn grapheme_span(text: &str, byte: usize) -> Range<usize> {
    let start = GraphemeSide::Before.snap(text, byte);
    start..GraphemeSide::After.adjacent(text, start)
}

/// Unsubmitted UI text, separate from the address last confirmed by Servo.
/// A present, empty draft is still an edit, not an instruction to reload.
#[derive(Default)]
pub struct Editor {
    draft: Option<String>,
    caret: Caret,
}

fn is_single_line_input(text: &str) -> bool {
    !text.is_empty()
        && !text
            .chars()
            .any(|character| character.is_control() || matches!(character, '\u{2028}' | '\u{2029}'))
}

impl Editor {
    pub fn value<'a>(&'a self, confirmed: &'a str) -> &'a str {
        self.draft.as_deref().unwrap_or(confirmed)
    }

    pub fn cancel(&mut self) {
        *self = Self::default();
    }

    pub fn select_all(&mut self) {
        self.caret = Caret::All;
    }

    pub fn selection(&self, confirmed: &str) -> Range<usize> {
        let (anchor, head) = self.caret.endpoints(self.value(confirmed));
        anchor.min(head)..anchor.max(head)
    }

    /// The moving edge to keep in view, including when selecting backwards.
    pub fn selection_head(&self, confirmed: &str) -> usize {
        self.caret.endpoints(self.value(confirmed)).1
    }

    /// Place the pointer-selected edge without changing the draft or confirmation.
    /// Shift keeps the original edge, even after the head crosses it.
    pub fn point_at(&mut self, confirmed: &str, byte: usize, extend: bool) {
        let text = self.value(confirmed);
        let head = GraphemeSide::Before.snap(text, byte);
        self.caret = if extend {
            Caret::Range {
                anchor: self.caret.endpoints(text).0,
                head,
            }
        } else {
            Caret::At(head)
        };
    }

    pub fn insert(&mut self, confirmed: &str, text: &str) {
        if is_single_line_input(text) {
            self.replace(confirmed, self.selection(confirmed), text);
        }
    }

    pub fn selected_text<'a>(&'a self, confirmed: &'a str) -> Option<&'a str> {
        let selection = self.selection(confirmed);
        (!selection.is_empty()).then(|| &self.value(confirmed)[selection])
    }

    /// Paste plain single-line text into the draft, without submitting it.
    pub fn paste_text(&mut self, confirmed: &str, text: &str) -> bool {
        let selection = self.selection(confirmed);
        let kept = self.value(confirmed).len() - selection.len();
        if text.len() > MAX_PASTED_DRAFT_BYTES.saturating_sub(kept) || !is_single_line_input(text) {
            return false;
        }
        self.replace(confirmed, selection, text);
        true
    }

    pub fn edit(&mut self, confirmed: &str, key: EditKey) {
        let text = self.value(confirmed);
        let (anchor, head) = self.caret.endpoints(text);
        let selection = anchor.min(head)..anchor.max(head);
        let previous = || GraphemeSide::Before.adjacent(text, selection.start);
        let next = || GraphemeSide::After.adjacent(text, selection.end);
        self.caret = match key {
            EditKey::Left if !selection.is_empty() => Caret::At(selection.start),
            EditKey::Right if !selection.is_empty() => Caret::At(selection.end),
            EditKey::Left => Caret::At(previous()),
            EditKey::Right => Caret::At(next()),
            EditKey::Home => Caret::At(0),
            EditKey::End => Caret::End,
            EditKey::SelectLeft => Caret::Range {
                anchor,
                head: GraphemeSide::Before.adjacent(text, head),
            },
            EditKey::SelectRight => Caret::Range {
                anchor,
                head: GraphemeSide::After.adjacent(text, head),
            },
            EditKey::SelectHome => Caret::Range { anchor, head: 0 },
            EditKey::SelectEnd => Caret::Range {
                anchor,
                head: text.len(),
            },
            EditKey::Backspace | EditKey::Delete => {
                let removed = match (selection.is_empty(), key) {
                    (true, EditKey::Backspace) => previous()..selection.end,
                    (true, _) => selection.start..next(),
                    (false, _) => selection,
                };
                if !removed.is_empty() {
                    self.replace(confirmed, removed, "");
                }
                return;
            }
        };
    }

    fn replace(&mut self, confirmed: &str, range: Range<usize>, text: &str) {
        let inserted_end = range.start + text.len();
        let draft = self.draft.get_or_insert_with(|| confirmed.to_owned());
        draft.replace_range(range, text);
        // Inserting or removing text can join clusters across the old caret.
        // Leave the caret after the joined cluster, without changing its text.
        self.caret = Caret::At(GraphemeSide::After.snap(draft, inserted_end));
    }
}

/// Native clipboard actions explicitly requested by the address field.
#[cfg(feature = "native-ui")]
pub mod clipboard {
    use super::Editor;
    use gpui::{App, ClipboardEntry, ClipboardItem, Global};

    /// In-process only. The owned smoke example installs this before dispatching
    /// any clipboard key, so its actions never touch the desktop clipboard.
    #[doc(hidden)]
    #[derive(Default)]
    pub struct Fixture {
        pub item: Option<ClipboardItem>,
        pub reads: usize,
        pub writes: usize,
    }

    impl Global for Fixture {}

    pub fn copy(editor: &Editor, confirmed: &str, cx: &mut App) {
        let Some(text) = editor.selected_text(confirmed) else {
            return;
        };
        let item = ClipboardItem::new_string(text.to_owned());
        if cx.has_global::<Fixture>() {
            let fixture = cx.global_mut::<Fixture>();
            fixture.item = Some(item);
            fixture.writes += 1;
        } else {
            cx.write_to_clipboard(item);
        }
    }

    pub fn paste(editor: &mut Editor, confirmed: &str, cx: &mut App) -> bool {
        let item = if cx.has_global::<Fixture>() {
            let fixture = cx.global_mut::<Fixture>();
            fixture.reads += 1;
            fixture.item.clone()
        } else {
            cx.read_from_clipboard()
        };
        let Some(item) = item else { return false };
        // ClipboardItem::text may concatenate entries or turn file paths into
        // text. Only a single plain-text entry is an address draft input.
        let mut text = item.entries().iter().filter_map(|entry| match entry {
            ClipboardEntry::String(string) => Some(string.text().as_str()),
            _ => None,
        });
        let Some(value) = text.next() else {
            return false;
        };
        text.next().is_none() && editor.paste_text(confirmed, value)
    }
}

fn valid_authority(url: &Url) -> bool {
    url.has_host() && url.username().is_empty() && url.password().is_none()
}
impl Query {
    /// Build a URL for a configured HTTPS provider with a single q parameter.
    pub fn url(&self, mut provider: Url) -> Result<Url, Error> {
        if provider.scheme() != "https"
            || !valid_authority(&provider)
            || provider.query_pairs().any(|(key, _)| key == "q")
        {
            return Err(Error::Invalid);
        }
        provider.query_pairs_mut().append_pair("q", &self.0);
        Ok(provider)
    }
}

pub fn parse(input: &str) -> Result<Intent, Error> {
    if input.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let text = input.trim();
    if text.is_empty() {
        return Err(Error::Empty);
    }
    if text.contains('\\') || text.starts_with(['/', '?', '#']) {
        return Err(Error::Invalid);
    }
    let explicit = text
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || text
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let authority = if explicit {
        text.split_once("://").unwrap().1
    } else {
        text
    }
    .split(['/', '?', '#'])
    .next()
    .unwrap();
    if authority.is_empty() || authority.contains('@') {
        return Err(Error::Invalid);
    }
    let url = if explicit {
        Url::parse(text)
    } else {
        let host = authority.split(':').next().unwrap();
        let looks_like_host = host.contains('.')
            || host.eq_ignore_ascii_case("localhost")
            || authority.starts_with('[');
        if authority.contains(':') && !looks_like_host {
            return Err(Error::Unsupported);
        }
        if !looks_like_host || authority.contains(char::is_whitespace) {
            if text.contains("://")
                || text.contains('@')
                || (!authority.contains(char::is_whitespace) && text.contains('/'))
            {
                return Err(Error::Invalid);
            }
            return Ok(Intent::Search(Query(text.to_owned())));
        }
        Url::parse(&format!("https://{text}"))
    }
    .map_err(|_| Error::Invalid)?;
    if !valid_authority(&url) {
        return Err(Error::Invalid);
    }
    Ok(Intent::Navigate(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    use EditKey::*;

    #[test]
    fn submitting_an_unedited_field_uses_its_visible_url() {
        let current = "http://127.0.0.1:8000/about";
        let editor = Editor::default();
        assert_eq!(
            parse(editor.value(current)),
            Ok(Intent::Navigate(Url::parse(current).unwrap()))
        );
        assert_eq!(parse(editor.value("")), Err(Error::Empty));
    }

    #[test]
    fn explicit_empty_draft_never_submits_the_confirmed_url() {
        let current = "http://127.0.0.1:8000/";
        let mut editor = Editor::default();
        editor.select_all();
        assert_eq!(editor.selection(current), 0..current.len());
        editor.edit(current, Delete);
        assert_eq!(editor.value(current), "");
        assert_eq!(parse(editor.value(current)), Err(Error::Empty));
        for (text, error) in [
            ("  ", Error::Empty),
            ("/", Error::Invalid),
            ("data:text,hello", Error::Unsupported),
        ] {
            editor.select_all();
            editor.insert(current, text);
            assert_eq!(editor.value(current), text);
            assert_eq!(parse(editor.value(current)), Err(error));
        }
        editor.select_all();
        editor.insert(current, "чай");
        assert!(matches!(
            parse(editor.value(current)),
            Ok(Intent::Search(_))
        ));
        editor.cancel();
        assert_eq!(editor.value(current), current);
    }

    #[test]
    fn copy_reads_the_selected_visible_draft_and_no_collapsed_selection() {
        let current = "http://127.0.0.1:8000/";
        let mut editor = Editor::default();
        assert!(editor.selected_text(current).is_none());
        editor.select_all();
        assert!(editor.selected_text(current) == Some(current));
        editor.insert(current, "черновик");
        assert!(editor.selected_text(current).is_none());
        editor.select_all();
        assert!(editor.selected_text(current) == Some("черновик"));
        assert_eq!(editor.value(current), "черновик");
    }

    #[test]
    fn paste_inserts_unicode_at_the_caret_or_replaces_the_selection() {
        let current = "а🦊б";
        let mut editor = Editor::default();
        editor.edit(current, Left);
        assert!(editor.paste_text(current, "日"));
        assert_eq!(editor.value(current), "а🦊日б");
        assert_eq!(editor.selection(current), 9..9);
        editor.select_all();
        assert!(editor.paste_text(current, "/about"));
        assert_eq!(editor.value(current), "/about");
        editor.cancel();
        assert_eq!(editor.value(current), current);
    }

    #[test]
    fn empty_control_multiline_and_oversize_paste_preserve_the_draft() {
        let current = "http://127.0.0.1:8000/";
        let mut editor = Editor::default();
        editor.select_all();
        for rejected in [
            "",
            "a\nb",
            "a\rb",
            "a\tb",
            "a\0b",
            "a\u{2028}b",
            "a\u{2029}b",
        ] {
            assert!(!editor.paste_text(current, rejected));
            assert_eq!(editor.selection(current), 0..current.len());
            assert_eq!(editor.value(current), current);
        }
        let limit = "x".repeat(2048);
        let too_long = format!("{limit}y");
        assert!(!editor.paste_text(current, &too_long));
        assert!(editor.paste_text(current, &limit));
        assert!(!editor.paste_text(current, "z"));
        assert_eq!(editor.value(current).len(), 2048);
    }

    #[test]
    fn edits_at_the_caret_across_unicode_boundaries() {
        let current = "а🦊б";
        let mut editor = Editor::default();
        editor.edit(current, Left);
        assert_eq!(editor.selection(current), 6..6);
        editor.edit(current, Backspace);
        assert_eq!(editor.value(current), "аб");
        assert_eq!(editor.selection(current), 2..2);
        editor.insert(current, "é");
        editor.edit(current, Delete);
        assert_eq!(editor.value(current), "аé");
        editor.edit(current, Home);
        editor.edit(current, Right);
        editor.insert(current, "日");
        assert_eq!(editor.value(current), "а日é");
        editor.edit(current, End);
        editor.insert(current, "/");
        assert_eq!(editor.value(current), "а日é/");
        editor.insert(current, "\n");
        assert_eq!(editor.value(current), "а日é/");
    }

    #[test]
    fn left_right_backspace_and_delete_keep_extended_graphemes_whole() {
        for grapheme in ["e\u{301}", "👩‍💻", "🇺🇳"] {
            let text = format!("a{grapheme}z");
            let after = 1 + grapheme.len();
            let mut editor = Editor::default();
            editor.edit(&text, Left);
            assert_eq!(editor.selection(&text), after..after);
            editor.edit(&text, Left);
            assert_eq!(editor.selection(&text), 1..1);
            editor.edit(&text, Right);
            assert_eq!(editor.selection(&text), after..after);
            editor.edit(&text, Backspace);
            assert_eq!(editor.value(&text), "az");
            assert_eq!(editor.selection(&text), 1..1);

            let mut editor = Editor::default();
            editor.edit(&text, Home);
            editor.edit(&text, Right);
            editor.edit(&text, Delete);
            assert_eq!(editor.value(&text), "az");
            assert_eq!(editor.selection(&text), 1..1);
        }
    }

    #[test]
    fn insertion_moves_past_the_whole_new_grapheme_when_neighbors_join() {
        let text = "\u{301}z";
        let mut editor = Editor::default();
        editor.edit(text, Home);
        editor.insert(text, "e");
        assert_eq!(editor.value(text), "e\u{301}z");
        let end = "e\u{301}".len();
        assert_eq!(editor.selection(text), end..end);
        editor.edit(text, Backspace);
        assert_eq!(editor.value(text), "z");

        let text = "👩💻z";
        let mut editor = Editor::default();
        editor.edit(text, Home);
        editor.edit(text, Right);
        assert!(editor.paste_text(text, "\u{200d}"));
        assert_eq!(editor.value(text), "👩‍💻z");
        let end = "👩‍💻".len();
        assert_eq!(editor.selection(text), end..end);
        editor.edit(text, Delete);
        assert_eq!(editor.value(text), "👩‍💻");
    }

    #[test]
    fn dropping_a_separator_cannot_leave_the_caret_inside_a_joined_flag() {
        let text = "🇦x🇧z";
        for key in [Backspace, Delete] {
            let mut editor = Editor::default();
            editor.edit(text, Home);
            editor.edit(text, Right);
            if matches!(key, Backspace) {
                editor.edit(text, Right);
            }
            editor.edit(text, key);
            assert_eq!(editor.value(text), "🇦🇧z");
            let end = "🇦🇧".len();
            assert_eq!(editor.selection(text), end..end);
            editor.edit(text, Backspace);
            assert_eq!(editor.value(text), "z");
        }
    }

    #[test]
    fn stale_offsets_clamp_to_a_real_grapheme_boundary() {
        let text = "ae\u{301}z";
        for byte in [2, 3] {
            let editor = Editor {
                draft: None,
                caret: Caret::At(byte),
            };
            assert_eq!(editor.selection(text), 1..1);
        }
    }

    #[test]
    fn ascii_editing_and_an_explicit_empty_draft_are_unchanged() {
        let text = "abc";
        let mut editor = Editor::default();
        editor.edit(text, Left);
        editor.edit(text, Delete);
        editor.insert(text, "d");
        assert_eq!(editor.value(text), "abd");
        assert_eq!(editor.selection(text), 3..3);
        editor.select_all();
        editor.edit(text, Backspace);
        assert_eq!(editor.value(text), "");
        assert_eq!(editor.selection(text), 0..0);
        editor.cancel();
        assert_eq!(editor.value(text), text);
    }

    fn assert_rejected_unicode_separator_preserves_draft(rejected: &str) {
        let confirmed = "original-address";
        let draft = "а👩‍💻z";
        let caret = draft.len() - 1;
        for select_all in [false, true] {
            let mut editor = Editor::default();
            editor.select_all();
            editor.insert(confirmed, draft);
            editor.edit(confirmed, EditKey::Left);
            if select_all {
                editor.select_all();
            }
            let selection = if select_all {
                0..draft.len()
            } else {
                caret..caret
            };
            assert_eq!(editor.selection(confirmed), selection);

            editor.insert(confirmed, rejected);
            assert_eq!(
                editor.value(confirmed),
                draft,
                "rejected insert changed the draft"
            );
            assert_eq!(editor.selection(confirmed), selection);
            assert!(!editor.paste_text(confirmed, rejected));
            assert_eq!(editor.value(confirmed), draft);
            assert_eq!(editor.selection(confirmed), selection);
        }
    }

    #[test]
    fn unicode_separator_line_does_not_replace_draft_or_selection() {
        assert_rejected_unicode_separator_preserves_draft("first\u{2028}second");
    }

    #[test]
    fn unicode_separator_paragraph_does_not_replace_draft_or_selection() {
        assert_rejected_unicode_separator_preserves_draft("first\u{2029}second");
    }

    #[test]
    fn rejected_paste_preserves_the_utf8_draft_and_caret() {
        let current = "a👩‍💻z";
        let mut editor = Editor::default();
        editor.edit(current, Left);
        let before = editor.selection(current);
        for rejected in ["\u{2028}", "\n", &"x".repeat(MAX_PASTED_DRAFT_BYTES)] {
            assert!(!editor.paste_text(current, rejected));
            assert_eq!(editor.value(current), current);
            assert_eq!(editor.selection(current), before);
            assert!(editor.draft.is_none());
        }
    }

    #[test]
    fn arrows_collapse_selection_and_deletion_at_edges_is_a_noop() {
        let current = "а";
        let mut editor = Editor::default();
        editor.edit(current, Delete);
        assert_eq!(editor.value(current), current);
        editor.select_all();
        editor.edit(current, Left);
        assert_eq!(editor.selection(current), 0..0);
        editor.edit(current, Backspace);
        assert_eq!(editor.value(current), current);
        editor.select_all();
        editor.edit(current, Right);
        assert_eq!(editor.selection(current), 2..2);
    }
}
