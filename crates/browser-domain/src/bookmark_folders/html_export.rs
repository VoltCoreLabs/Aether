//! A bounded, inert Netscape-style export of the existing bookmark tree.

use crate::BrowserState;

use super::{BookmarkFolderError, BookmarkFolders, BookmarkItem};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_FOLDER_DEPTH: usize = 64;

const HEADER: &str = concat!(
    "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n",
    "<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n",
    "<TITLE>Bookmarks</TITLE>\n",
    "<H1>Bookmarks</H1>\n",
    "<DL><p>\n",
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkExportError {
    Tree(BookmarkFolderError),
    /// A control character would make the line-oriented interchange lossy.
    NonPortableText,
    DepthLimit,
    SizeLimit,
    Allocation,
}

impl From<BookmarkFolderError> for BookmarkExportError {
    fn from(error: BookmarkFolderError) -> Self {
        Self::Tree(error)
    }
}

impl BookmarkFolders {
    /// Encode one current regular profile's owned tree as a complete UTF-8
    /// bookmark document. This is explicit disclosure of its stored targets:
    /// the result can contain private user data and must not be logged.
    ///
    /// At most 64 nested folders and 8 MiB of encoded output are accepted.
    /// Reject unsupported controls or overflow without returning partial
    /// output. This reads no files, resolves no addresses, and opens no views.
    pub fn export_netscape_html(
        &self,
        state: &BrowserState,
    ) -> Result<String, BookmarkExportError> {
        // Count the escaped bytes and reject invalid input before reserving
        // document storage. Both passes borrow the exact same live tree.
        let bytes = render(self, state, None)?;
        let mut html = String::new();
        html.try_reserve_exact(bytes)
            .map_err(|_| BookmarkExportError::Allocation)?;
        render(self, state, Some(&mut html))?;
        Ok(html)
    }
}

fn render(
    tree: &BookmarkFolders,
    state: &BrowserState,
    output: Option<&mut String>,
) -> Result<usize, BookmarkExportError> {
    let root = tree.items(state, None)?;
    let mut writer = Writer { bytes: 0, output };
    writer.write(HEADER)?;
    // Iterators borrow already ordered slices: no per-item copy or recursion.
    let mut stack = vec![root.iter()];
    while let Some(children) = stack.last_mut() {
        match children.next().copied() {
            Some(BookmarkItem::Folder(id)) => {
                // The root iterator is not a folder. Before pushing, the
                // current stack length equals the depth of this next folder.
                if stack.len() > MAX_FOLDER_DEPTH {
                    return Err(BookmarkExportError::DepthLimit);
                }
                let folder = tree.folder(state, id)?;
                writer.write("<DT><H3>")?;
                writer.escaped(folder.name())?;
                writer.write("</H3>\n<DL><p>\n")?;
                stack.push(tree.items(state, Some(id))?.iter());
            }
            Some(BookmarkItem::Page(id)) => {
                let page = tree.page(state, id)?;
                writer.write("<DT><A HREF=\"")?;
                // This is the model's canonical credential-free HTTP(S)
                // target; no raw attribute names/values enter this renderer.
                writer.escaped(page.target())?;
                writer.write("\">")?;
                writer.escaped(page.title())?;
                writer.write("</A>\n")?;
            }
            None => {
                stack.pop();
                writer.write(if stack.is_empty() {
                    "</DL>\n"
                } else {
                    "</DL><p>\n"
                })?;
            }
        }
    }
    Ok(writer.bytes)
}

struct Writer<'a> {
    bytes: usize,
    output: Option<&'a mut String>,
}

impl Writer<'_> {
    fn checked_end(&self, count: usize) -> Result<usize, BookmarkExportError> {
        self.bytes
            .checked_add(count)
            .filter(|&end| end <= MAX_BYTES)
            .ok_or(BookmarkExportError::SizeLimit)
    }

    fn write(&mut self, chunk: &str) -> Result<(), BookmarkExportError> {
        self.bytes = self.checked_end(chunk.len())?;
        if let Some(output) = self.output.as_mut() {
            output.push_str(chunk);
        }
        Ok(())
    }

    fn escaped(&mut self, input: &str) -> Result<(), BookmarkExportError> {
        // Escaping does not shorten the input. Reject a too-large field even
        // before scanning it, then account for every individual expansion.
        self.checked_end(input.len())?;
        let mut start = 0;
        for (offset, c) in input.char_indices() {
            let entity = match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' => "&quot;",
                '\'' => "&#39;",
                c if c.is_control() => return Err(BookmarkExportError::NonPortableText),
                _ => continue,
            };
            self.write(&input[start..offset])?;
            self.write(entity)?;
            start = offset + c.len_utf8();
        }
        self.write(&input[start..])
    }
}
