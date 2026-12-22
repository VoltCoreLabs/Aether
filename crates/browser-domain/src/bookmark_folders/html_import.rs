//! Inert Netscape bookmark interchange; never renders or fetches HTML resources.
use std::cell::RefCell;

use super::{BookmarkFolderError, BookmarkFolderId, BookmarkFolders, BookmarkId};
use crate::{BrowserState, ProfileId};
use html5ever::tokenizer::{
    BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

const MAX_INPUT: usize = 8 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
const MAX_ITEMS: usize = 32_768;
const MAX_FIELD: usize = 64 * 1024;
const MAX_TOKENS: usize = 512 * 1024;
const MAX_ATTRS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkImportError {
    InvalidDocument,
    Limit,
    Tree(BookmarkFolderError),
}

impl From<BookmarkFolderError> for BookmarkImportError {
    fn from(error: BookmarkFolderError) -> Self {
        Self::Tree(error)
    }
}
type Error = BookmarkImportError;

impl BookmarkFolders {
    /// Build a NEW tree for this live regular profile. IDs are local to the result.
    /// No merge, overwrite, files, network or WebView. A failure returns no tree.
    /// Accept the UTF-8 Netscape DT/A and DT/H3 + DL subset. Ignore metadata on
    /// accepted tags; reject unknown elements rather than silently dropping items.
    pub fn import_netscape_html(
        state: &BrowserState,
        owner: ProfileId,
        html: &str,
    ) -> Result<Self, BookmarkImportError> {
        let tree = Self::new(state, owner)?;
        if html.len() > MAX_INPUT {
            return Err(Error::Limit);
        }
        let sink = Sink(RefCell::new(Ok(Parser {
            state,
            tree,
            phase: Phase::Header,
            doctype: false,
            stack: Vec::new(),
            item: false,
            pending: None,
            capture: None,
            items: 0,
            tokens: 0,
        })));
        // Tokenization only. No tree builder, script handler, resource loader in this importer.
        let tok = Tokenizer::new(
            sink,
            TokenizerOpts {
                exact_errors: true,
                ..Default::default()
            },
        );
        let input = BufferQueue::default();
        // Stop feeding after the first rejection, including a rejected early
        // folder when a large remaining document contains many later entries.
        let mut rest = html;
        while !rest.is_empty() {
            let mut end = rest.len().min(16 * 1024);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            let (chunk, later) = rest.split_at(end);
            input.push_back(chunk.into());
            let _ = tok.feed(&input);
            if let Err(error) = &*tok.sink.0.borrow() {
                return Err(*error);
            }
            rest = later;
        }
        tok.end();
        Ok(tok.sink.0.into_inner()?.tree)
    }
}

struct Sink<'a>(RefCell<Result<Parser<'a>, Error>>);
impl TokenSink for Sink<'_> {
    type Handle = ();
    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut slot = self.0.borrow_mut();
        if let Ok(parser) = slot.as_mut()
            && let Err(error) = parser.consume(token)
        {
            *slot = Err(error);
        }
        TokenSinkResult::Continue
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Header,
    List,
    End,
}
enum Field {
    Header(&'static str),
    Folder,
    Page(String),
}
impl Field {
    fn tag(&self) -> &str {
        match self {
            Self::Header(name) => name,
            Self::Folder => "h3",
            Self::Page(_) => "a",
        }
    }
}
struct Parser<'a> {
    state: &'a BrowserState,
    tree: BookmarkFolders,
    phase: Phase,
    doctype: bool,
    stack: Vec<BookmarkFolderId>,
    item: bool,
    pending: Option<BookmarkFolderId>,
    capture: Option<(Field, String)>,
    items: usize,
    tokens: usize,
}
impl Parser<'_> {
    fn consume(&mut self, token: Token) -> Result<(), Error> {
        self.tokens += 1;
        if self.tokens > MAX_TOKENS {
            return Err(Error::Limit);
        }
        match token {
            Token::DoctypeToken(d)
                if self.phase == Phase::Header
                    && !self.doctype
                    && d.name.as_deref() == Some("netscape-bookmark-file-1")
                    && !d.force_quirks
                    && d.public_id.is_none()
                    && d.system_id.is_none() =>
            {
                self.doctype = true;
                Ok(())
            }
            Token::CommentToken(_) if self.capture.is_none() => Ok(()),
            Token::CharacterTokens(text) => self.text(&text),
            Token::TagToken(tag) if self.doctype => self.tag(tag),
            Token::EOFToken if self.phase == Phase::End && self.capture.is_none() => Ok(()),
            _ => Err(Error::InvalidDocument),
        }
    }
    fn text(&mut self, text: &str) -> Result<(), Error> {
        match self.capture.as_mut() {
            Some((Field::Header(_), _)) => Ok(()),
            Some((_, value)) => {
                if value.len() + text.len() > MAX_FIELD {
                    return Err(Error::Limit);
                }
                if text.chars().any(char::is_control) {
                    return Err(Error::InvalidDocument);
                }
                value.push_str(text);
                Ok(())
            }
            None if text.bytes().all(|b| b.is_ascii_whitespace()) => Ok(()),
            None => Err(Error::InvalidDocument),
        }
    }
    fn tag(&mut self, tag: Tag) -> Result<(), Error> {
        if tag.attrs.len() > MAX_ATTRS
            || tag
                .attrs
                .iter()
                .any(|a| a.name.local.len() > MAX_FIELD || a.value.len() > MAX_FIELD)
        {
            return Err(Error::Limit);
        }
        let name = tag.name.as_ref();
        if let Some((field, _)) = &self.capture {
            if tag.kind != TagKind::EndTag || name != field.tag() {
                return Err(Error::InvalidDocument);
            }
            return self.finish_field();
        }
        if tag.self_closing && !matches!(name, "meta" | "p") {
            return Err(Error::InvalidDocument);
        }
        use TagKind::{EndTag as End, StartTag as Start};
        match (self.phase, tag.kind, name) {
            (Phase::Header, Start, "meta") => {}
            (Phase::Header, Start, "title" | "h1") => {
                let name = if name == "h1" { "h1" } else { "title" };
                self.capture = Some((Field::Header(name), String::new()));
            }
            (Phase::Header, Start, "dl") => self.phase = Phase::List,
            (Phase::List | Phase::End, _, "p") => {}
            (Phase::List, Start, "dt") if !self.item && self.pending.is_none() => self.item = true,
            (Phase::List, End, "dt") if !self.item => {}
            (Phase::List, Start, "a" | "h3") if self.item => {
                self.items += 1;
                if self.items > MAX_ITEMS {
                    return Err(Error::Limit);
                }
                let field = if name == "h3" {
                    if self.stack.len() >= MAX_DEPTH {
                        return Err(Error::Limit);
                    }
                    Field::Folder
                } else {
                    let url = tag
                        .attrs
                        .iter()
                        .find(|a| a.name.local == html5ever::local_name!("href"))
                        .ok_or(Error::InvalidDocument)?;
                    Field::Page(url.value.to_string())
                };
                self.item = false;
                self.capture = Some((field, String::new()));
            }
            (Phase::List, Start, "dl") if !self.item => self
                .stack
                .push(self.pending.take().ok_or(Error::InvalidDocument)?),
            (Phase::List, End, "dl") if !self.item && self.pending.is_none() => {
                if self.stack.pop().is_none() {
                    self.phase = Phase::End
                }
            }
            _ => return Err(Error::InvalidDocument),
        }
        Ok(())
    }
    fn finish_field(&mut self) -> Result<(), Error> {
        let (field, text) = self.capture.take().ok_or(Error::InvalidDocument)?;
        let parent = self.stack.last().copied();
        let ordinal = self.items as u64;
        match field {
            Field::Header(_) => {}
            Field::Folder => {
                let id = BookmarkFolderId::new(ordinal).ok_or(Error::Limit)?;
                self.tree.create(self.state, id, parent, text)?;
                self.pending = Some(id);
            }
            Field::Page(input) => {
                let id = BookmarkId::new(ordinal).ok_or(Error::Limit)?;
                self.tree.add_page(self.state, id, parent, text, &input)?;
            }
        }
        Ok(())
    }
}
