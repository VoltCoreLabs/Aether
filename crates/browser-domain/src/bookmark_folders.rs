//! In-memory, profile-local bookmark tree with inert HTTP(S) targets.
//!
//! Separate from the workspace tree for open tabs. HTML interchange works on
//! supplied text only, without navigation, storage or any filesystem access.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    num::NonZeroU64,
    sync::Arc,
};

use url::Url;

mod html_export;
mod html_import;

pub use html_export::BookmarkExportError;
pub use html_import::BookmarkImportError;

use super::{BrowserState, Profile, ProfileId, ProfileMode, move_before, normalized_name};

id_type!(BookmarkFolderId);
id_type!(BookmarkId);

/// A slot in a root or folder's mixed display order. Both ID namespaces are
/// local to one live bookmark tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkItem {
    Folder(BookmarkFolderId),
    Page(BookmarkId),
}

/// Inert page metadata, not a navigation request or permission. Do not log
/// the actual target: it can contain user data in the path, query or fragment.
pub struct BookmarkPage {
    parent: Option<BookmarkFolderId>,
    title: String,
    target: Arc<Url>,
}

impl BookmarkPage {
    pub fn parent(&self) -> Option<BookmarkFolderId> {
        self.parent
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    /// Canonical HTTP(S) serialization, including its query and fragment.
    pub fn target(&self) -> &str {
        self.target.as_str()
    }
}

#[derive(Debug, Default)]
struct BookmarkOrder {
    // Preserve the legacy borrowed folders-only view. Every folder ID in
    // items occurs once and in this same relative order.
    folders: Vec<BookmarkFolderId>,
    items: Vec<BookmarkItem>,
}

impl BookmarkOrder {
    fn push_folder(&mut self, id: BookmarkFolderId) {
        self.folders.push(id);
        self.items.push(BookmarkItem::Folder(id));
    }

    fn remove_folder(&mut self, index: usize) {
        let id = self.folders.remove(index);
        self.items.retain(|&item| item != BookmarkItem::Folder(id));
    }

    fn reorder_folders(&mut self, from: usize, to: usize) {
        move_before(&mut self.folders, from, to);
        // Permute only the existing folder slots, preserving the positions
        // of all page slots for folder-only reorder operations.
        let folder_slots = self.items.iter_mut().filter_map(|item| match item {
            BookmarkItem::Folder(id) => Some(id),
            BookmarkItem::Page(_) => None,
        });
        for (slot, id) in folder_slots.zip(self.folders.iter().copied()) {
            *slot = id;
        }
    }
}

#[derive(Debug)]
pub struct BookmarkFolder {
    parent: Option<BookmarkFolderId>,
    name: String,
    children: BookmarkOrder,
}

impl BookmarkFolder {
    pub fn parent(&self) -> Option<BookmarkFolderId> {
        self.parent
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BookmarkFolderError {
    ProfileNotFound,
    PrivateProfile,
    DifferentOpening,
    DuplicateId,
    EmptyName,
    FolderNotFound,
    DifferentParent,
    Cycle,
    PageNotFound,
    InvalidTarget,
    DuplicateTarget,
}

/// Ordered folders and pages for one live regular profile. Identity and target
/// uniqueness apply to this tree only; independent trees do not share data.
/// Ordinary state clones preserve the profile's live opening; independently
/// created or replayed profiles do not inherit this tree.
pub struct BookmarkFolders {
    owner: ProfileId,
    opening: Arc<()>,
    roots: BookmarkOrder,
    folders: HashMap<BookmarkFolderId, BookmarkFolder>,
    pages: HashMap<BookmarkId, BookmarkPage>,
    targets: HashSet<Arc<Url>>,
}

impl BookmarkFolders {
    pub fn new(state: &BrowserState, owner: ProfileId) -> Result<Self, BookmarkFolderError> {
        let profile = regular_profile(state, owner)?;
        Ok(Self {
            owner,
            opening: Arc::clone(&profile.opening),
            roots: BookmarkOrder::default(),
            folders: HashMap::new(),
            pages: HashMap::new(),
            targets: HashSet::new(),
        })
    }

    pub fn folder(
        &self,
        state: &BrowserState,
        id: BookmarkFolderId,
    ) -> Result<&BookmarkFolder, BookmarkFolderError> {
        self.check_opening(state)?;
        self.folders
            .get(&id)
            .ok_or(BookmarkFolderError::FolderNotFound)
    }

    /// Direct children in display order; None selects the root list.
    pub fn children(
        &self,
        state: &BrowserState,
        parent: Option<BookmarkFolderId>,
    ) -> Result<&[BookmarkFolderId], BookmarkFolderError> {
        Ok(&self.order(state, parent)?.folders)
    }

    /// Pages and direct subfolders in the same display order.
    pub fn items(
        &self,
        state: &BrowserState,
        parent: Option<BookmarkFolderId>,
    ) -> Result<&[BookmarkItem], BookmarkFolderError> {
        Ok(&self.order(state, parent)?.items)
    }

    pub fn page(
        &self,
        state: &BrowserState,
        id: BookmarkId,
    ) -> Result<&BookmarkPage, BookmarkFolderError> {
        self.check_opening(state)?;
        self.pages.get(&id).ok_or(BookmarkFolderError::PageNotFound)
    }

    /// Append an inert absolute HTTP(S) target to its owning folder or root.
    /// The full canonical URL must be unique in this tree, regardless of
    /// placement. Input errors never occupy an ID or add a slot to the tree.
    pub fn add_page(
        &mut self,
        state: &BrowserState,
        id: BookmarkId,
        parent: Option<BookmarkFolderId>,
        title: String,
        input: &str,
    ) -> Result<(), BookmarkFolderError> {
        self.check_opening(state)?;
        if self.pages.contains_key(&id) {
            return Err(BookmarkFolderError::DuplicateId);
        }
        let title = normalized_name(title).map_err(|_| BookmarkFolderError::EmptyName)?;
        let target = parse_target(input)?;
        if self.targets.contains(&target) {
            return Err(BookmarkFolderError::DuplicateTarget);
        }
        let target = Arc::new(target);
        self.order_mut(parent)?.items.push(BookmarkItem::Page(id));
        self.targets.insert(Arc::clone(&target));
        self.pages.insert(
            id,
            BookmarkPage {
                parent,
                title,
                target,
            },
        );
        Ok(())
    }

    fn order(
        &self,
        state: &BrowserState,
        parent: Option<BookmarkFolderId>,
    ) -> Result<&BookmarkOrder, BookmarkFolderError> {
        match parent {
            Some(id) => Ok(&self.folder(state, id)?.children),
            None => {
                self.check_opening(state)?;
                Ok(&self.roots)
            }
        }
    }

    /// Find all folders with this exact name, using the same trimming as
    /// creation. Matches are in display tree order (parent before children).
    /// Name comparisons are case-sensitive and do not match substrings.
    pub fn find_by_name(
        &self,
        state: &BrowserState,
        name: &str,
    ) -> Result<Vec<BookmarkFolderId>, BookmarkFolderError> {
        self.check_opening(state)?;
        let name = normalized_name(name.to_owned()).map_err(|_| BookmarkFolderError::EmptyName)?;
        let mut pending: Vec<_> = self.roots.folders.iter().rev().copied().collect();
        let mut matches = Vec::new();
        while let Some(id) = pending.pop() {
            let folder = self
                .folders
                .get(&id)
                .ok_or(BookmarkFolderError::FolderNotFound)?;
            if folder.name == name {
                matches.push(id);
            }
            pending.extend(folder.children.folders.iter().rev().copied());
        }
        Ok(matches)
    }

    /// Append a new folder to its parent's list (or to the root list).
    /// Only IDs identify folders; labels do not participate in lookup.
    pub fn create(
        &mut self,
        state: &BrowserState,
        id: BookmarkFolderId,
        parent: Option<BookmarkFolderId>,
        name: String,
    ) -> Result<(), BookmarkFolderError> {
        self.check_opening(state)?;
        if self.folders.contains_key(&id) {
            return Err(BookmarkFolderError::DuplicateId);
        }
        let name = normalized_name(name).map_err(|_| BookmarkFolderError::EmptyName)?;
        self.order_mut(parent)?.push_folder(id);
        self.folders.insert(
            id,
            BookmarkFolder {
                parent,
                name,
                children: BookmarkOrder::default(),
            },
        );
        Ok(())
    }

    /// Move a folder before a sibling or to the end of its existing list.
    /// The expected parent is checked even when appending. This never changes
    /// ownership, names, parents or the order of the folder's descendants.
    /// Page slots in the mixed list do not move.
    pub fn reorder(
        &mut self,
        state: &BrowserState,
        id: BookmarkFolderId,
        parent: Option<BookmarkFolderId>,
        before: Option<BookmarkFolderId>,
    ) -> Result<(), BookmarkFolderError> {
        let order = self.children(state, parent)?;
        let position = |target| {
            let item = self
                .folders
                .get(&target)
                .ok_or(BookmarkFolderError::FolderNotFound)?;
            if item.parent != parent {
                return Err(BookmarkFolderError::DifferentParent);
            }
            order
                .iter()
                .position(|&id| id == target)
                .ok_or(BookmarkFolderError::FolderNotFound)
        };
        let from = position(id)?;
        let to = before.map(position).transpose()?.unwrap_or(order.len());
        self.order_mut(parent)?.reorder_folders(from, to);
        Ok(())
    }

    /// Place a saved page before a page or folder in the same sibling list.
    /// No anchor appends the page; using itself is a validated no-op. Folder
    /// order, parent links, titles and targets do not change.
    pub fn reorder_page(
        &mut self,
        state: &BrowserState,
        id: BookmarkId,
        expected_parent: Option<BookmarkFolderId>,
        before: Option<BookmarkItem>,
    ) -> Result<(), BookmarkFolderError> {
        let order = self.items(state, expected_parent)?;
        let position = |item: BookmarkItem| {
            order
                .iter()
                .position(|&sibling| sibling == item)
                .ok_or_else(|| match item {
                    BookmarkItem::Page(id) if !self.pages.contains_key(&id) => {
                        BookmarkFolderError::PageNotFound
                    }
                    BookmarkItem::Folder(id) if !self.folders.contains_key(&id) => {
                        BookmarkFolderError::FolderNotFound
                    }
                    _ => BookmarkFolderError::DifferentParent,
                })
        };
        let from = position(BookmarkItem::Page(id))?;
        let to = before.map(position).transpose()?.unwrap_or(order.len());
        move_before(&mut self.order_mut(expected_parent)?.items, from, to);
        Ok(())
    }

    /// Move a folder and its descendants to the end of another sibling list.
    /// None selects the root list. A stale expected parent is rejected even
    /// when the requested parent equals it; a verified same-parent move is a
    /// no-op. Use reorder to change the position within the same list.
    pub fn move_to_parent(
        &mut self,
        state: &BrowserState,
        id: BookmarkFolderId,
        expected_parent: Option<BookmarkFolderId>,
        new_parent: Option<BookmarkFolderId>,
    ) -> Result<(), BookmarkFolderError> {
        if self.folder(state, id)?.parent != expected_parent {
            return Err(BookmarkFolderError::DifferentParent);
        }
        let from = self
            .children(state, expected_parent)?
            .iter()
            .position(|&sibling| sibling == id)
            .ok_or(BookmarkFolderError::FolderNotFound)?;
        if expected_parent == new_parent {
            return Ok(());
        }

        let mut ancestor = new_parent;
        while let Some(parent) = ancestor {
            if parent == id {
                return Err(BookmarkFolderError::Cycle);
            }
            ancestor = self
                .folders
                .get(&parent)
                .ok_or(BookmarkFolderError::FolderNotFound)?
                .parent;
        }

        // All three nodes are distinct in a valid tree. Borrow both lists and
        // the moved node before changing any of them.
        let (old_order, new_order, moved) = match (expected_parent, new_parent) {
            (Some(old), Some(new)) => {
                let [Some(old), Some(new), Some(moved)] =
                    self.folders.get_disjoint_mut([&old, &new, &id])
                else {
                    return Err(BookmarkFolderError::FolderNotFound);
                };
                (&mut old.children, &mut new.children, moved)
            }
            (None, Some(new)) => {
                let [Some(new), Some(moved)] = self.folders.get_disjoint_mut([&new, &id]) else {
                    return Err(BookmarkFolderError::FolderNotFound);
                };
                (&mut self.roots, &mut new.children, moved)
            }
            (Some(old), None) => {
                let [Some(old), Some(moved)] = self.folders.get_disjoint_mut([&old, &id]) else {
                    return Err(BookmarkFolderError::FolderNotFound);
                };
                (&mut old.children, &mut self.roots, moved)
            }
            (None, None) => return Ok(()),
        };
        old_order.remove_folder(from);
        new_order.push_folder(id);
        moved.parent = new_parent;
        Ok(())
    }

    fn order_mut(
        &mut self,
        parent: Option<BookmarkFolderId>,
    ) -> Result<&mut BookmarkOrder, BookmarkFolderError> {
        match parent {
            Some(id) => self
                .folders
                .get_mut(&id)
                .map(|folder| &mut folder.children)
                .ok_or(BookmarkFolderError::FolderNotFound),
            None => Ok(&mut self.roots),
        }
    }

    fn check_opening(&self, state: &BrowserState) -> Result<(), BookmarkFolderError> {
        let profile = regular_profile(state, self.owner)?;
        if !Arc::ptr_eq(&self.opening, &profile.opening) {
            return Err(BookmarkFolderError::DifferentOpening);
        }
        Ok(())
    }
}

fn parse_target(input: &str) -> Result<Url, BookmarkFolderError> {
    // Do not accept a parser-repaired address or treat a missing scheme as
    // a search. Do not return the supplied string (or any credentials).
    let violation = Cell::new(false);
    let parsed = Url::options()
        .syntax_violation_callback(Some(&|_| violation.set(true)))
        .parse(input)
        .map_err(|_| BookmarkFolderError::InvalidTarget)?;
    if violation.get()
        || !matches!(parsed.scheme(), "http" | "https")
        || !parsed.has_host()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(BookmarkFolderError::InvalidTarget);
    }
    Ok(parsed)
}

fn regular_profile(
    state: &BrowserState,
    owner: ProfileId,
) -> Result<&Profile, BookmarkFolderError> {
    let profile = state
        .profile(owner)
        .ok_or(BookmarkFolderError::ProfileNotFound)?;
    if profile.mode() != ProfileMode::Regular {
        return Err(BookmarkFolderError::PrivateProfile);
    }
    Ok(profile)
}
