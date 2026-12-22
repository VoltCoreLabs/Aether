//! Search the selected live bookmark tree without navigating, persisting, or
//! returning copies of its potentially sensitive titles and targets.

use crate::{
    BrowserState,
    bookmark_folders::{BookmarkFolderError, BookmarkFolders, BookmarkId, BookmarkItem},
};

impl BookmarkFolders {
    /// Find pages whose title or canonical URL contains the trimmed query.
    /// Search compares Unicode-lowercased strings, not URL equivalence; it
    /// does not decode percent escapes or treat punctuation as a wildcard.
    /// Returns at most `limit` IDs in mixed depth-first display order. A blank
    /// query or zero limit returns no results, after checking the live owner.
    pub fn find_pages(
        &self,
        state: &BrowserState,
        query: &str,
        limit: usize,
    ) -> Result<Vec<BookmarkId>, BookmarkFolderError> {
        let root = self.items(state, None)?;
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let needle = query.to_lowercase();
        let mut hits = Vec::new();
        // Keep only borrowed iterators on the current ancestry, not a copy of
        // every sibling. Iteration avoids a recursive call per nested folder.
        let mut stack = vec![root.iter()];
        while let Some(items) = stack.last_mut() {
            match items.next().copied() {
                Some(BookmarkItem::Folder(id)) => {
                    stack.push(self.items(state, Some(id))?.iter());
                }
                Some(BookmarkItem::Page(id)) => {
                    let page = self.page(state, id)?;
                    if page.title().to_lowercase().contains(&needle)
                        || page.target().to_lowercase().contains(&needle)
                    {
                        hits.push(id);
                        if hits.len() == limit {
                            break;
                        }
                    }
                }
                None => {
                    stack.pop();
                }
            }
        }
        Ok(hits)
    }
}
