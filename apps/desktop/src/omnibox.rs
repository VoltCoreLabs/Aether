//! Edit and parse address text locally. No network requests or remote suggestions.
use std::ops::Range;
use url::Url;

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
    Backspace,
    Delete,
}

#[derive(Default)]
enum Caret {
    #[default]
    End,
    At(usize),
    All,
}

/// Unsubmitted UI text, separate from the address last confirmed by Servo.
/// A present, empty draft is still an edit, not an instruction to reload.
#[derive(Default)]
pub struct Editor {
    draft: Option<String>,
    caret: Caret,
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
        let text = self.value(confirmed);
        match self.caret {
            Caret::End => text.len()..text.len(),
            Caret::At(byte) => {
                let byte = text.floor_char_boundary(byte.min(text.len()));
                byte..byte
            }
            Caret::All => 0..text.len(),
        }
    }

    pub fn insert(&mut self, confirmed: &str, text: &str) {
        if !text.is_empty() && !text.chars().any(char::is_control) {
            self.replace(confirmed, self.selection(confirmed), text);
        }
    }

    pub fn edit(&mut self, confirmed: &str, key: EditKey) {
        let selection = self.selection(confirmed);
        let text = self.value(confirmed);
        // Offsets always land between UTF-8 scalar values.
        let previous = || {
            text[..selection.start]
                .char_indices()
                .next_back()
                .map_or(0, |(byte, _)| byte)
        };
        let next = || {
            selection.end
                + text[selection.end..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8)
        };
        self.caret = match key {
            EditKey::Left if !selection.is_empty() => Caret::At(selection.start),
            EditKey::Right if !selection.is_empty() => Caret::At(selection.end),
            EditKey::Left => Caret::At(previous()),
            EditKey::Right => Caret::At(next()),
            EditKey::Home => Caret::At(0),
            EditKey::End => Caret::End,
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
        self.caret = Caret::At(range.start + text.len());
        self.draft
            .get_or_insert_with(|| confirmed.to_owned())
            .replace_range(range, text);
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
