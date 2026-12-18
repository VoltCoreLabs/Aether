//! In-memory, profile-local folder hierarchy for bookmarks.
//!
//! This is separate from the workspace tree for open tabs. It neither owns
//! saved pages nor provides storage, import or export.

use std::{collections::HashMap, num::NonZeroU64, sync::Arc};

use super::{BrowserState, Profile, ProfileId, ProfileMode, move_before, normalized_name};

id_type!(BookmarkFolderId);

#[derive(Debug)]
pub struct BookmarkFolder {
    parent: Option<BookmarkFolderId>,
    name: String,
    children: Vec<BookmarkFolderId>,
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
}

/// Ordered folders for one live regular profile. Folder IDs are local to
/// this tree. Ordinary state clones preserve the profile's live opening;
/// independently created or replayed profiles do not inherit this tree.
pub struct BookmarkFolders {
    owner: ProfileId,
    opening: Arc<()>,
    roots: Vec<BookmarkFolderId>,
    folders: HashMap<BookmarkFolderId, BookmarkFolder>,
}

impl BookmarkFolders {
    pub fn new(state: &BrowserState, owner: ProfileId) -> Result<Self, BookmarkFolderError> {
        let profile = regular_profile(state, owner)?;
        Ok(Self {
            owner,
            opening: Arc::clone(&profile.opening),
            roots: Vec::new(),
            folders: HashMap::new(),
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
        let mut pending: Vec<_> = self.roots.iter().rev().copied().collect();
        let mut matches = Vec::new();
        while let Some(id) = pending.pop() {
            let folder = self
                .folders
                .get(&id)
                .ok_or(BookmarkFolderError::FolderNotFound)?;
            if folder.name == name {
                matches.push(id);
            }
            pending.extend(folder.children.iter().rev().copied());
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
        self.children_mut(parent)?.push(id);
        self.folders.insert(
            id,
            BookmarkFolder {
                parent,
                name,
                children: Vec::new(),
            },
        );
        Ok(())
    }

    /// Move a folder before a sibling or to the end of its existing list.
    /// The expected parent is checked even when appending. This never changes
    /// ownership, names, parents or the order of the folder's descendants.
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
        move_before(self.children_mut(parent)?, from, to);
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
        old_order.remove(from);
        new_order.push(id);
        moved.parent = new_parent;
        Ok(())
    }

    fn children_mut(
        &mut self,
        parent: Option<BookmarkFolderId>,
    ) -> Result<&mut Vec<BookmarkFolderId>, BookmarkFolderError> {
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
