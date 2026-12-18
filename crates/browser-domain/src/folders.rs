//! Workspace-local hierarchy with one ordered list per non-empty sibling group.
//! A move updates the parent link and sibling lists, never the descendants.
use super::{
    BrowserError, BrowserState, BrowserWindow, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    move_before, normalized_name,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Folder {
    workspace_id: WorkspaceId,
    parent: Option<FolderId>,
    name: String,
    collapsed: bool,
}

impl Folder {
    /// This folder's own setting, independent of any collapsed ancestors.
    pub fn is_collapsed(&self) -> bool {
        self.collapsed
    }

    pub fn workspace_id(&self) -> WorkspaceId {
        self.workspace_id
    }

    pub fn parent(&self) -> Option<FolderId> {
        self.parent
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

impl BrowserWindow {
    /// The folder of an open or still-restorable closed tab in this window.
    /// None means there is no association (including an unknown tab).
    pub fn tab_folder(&self, tab: TabId) -> Option<FolderId> {
        self.tab_folders.get(&tab).copied()
    }
}

impl BrowserState {
    pub(super) fn set_tab_folder(
        &mut self,
        window_id: WindowId,
        tab_id: TabId,
        folder_id: Option<FolderId>,
    ) -> Result<(), BrowserError> {
        let workspace = self
            .window(window_id)
            .ok_or(BrowserError::WindowNotFound)?
            .workspace_id();
        if self
            .tab(tab_id)
            .ok_or(BrowserError::TabNotFound)?
            .window_id()
            != window_id
        {
            return Err(BrowserError::TabNotInWindow);
        }
        self.set_folder_on_owned_tabs(window_id, workspace, &[tab_id], folder_id)
    }

    pub(super) fn set_tab_range_folder(
        &mut self,
        window_id: WindowId,
        tabs: &[TabId],
        folder_id: Option<FolderId>,
    ) -> Result<(), BrowserError> {
        let window = self.window(window_id).ok_or(BrowserError::WindowNotFound)?;
        let first = *tabs.first().ok_or(BrowserError::InvalidTabRange)?;
        let last = *tabs.last().ok_or(BrowserError::InvalidTabRange)?;
        // The strip belongs to this window; compare the entire slice so a
        // stale, duplicated, reordered or foreign member cannot be included.
        if window.tab_range(first, last) != Some(tabs) {
            return Err(BrowserError::InvalidTabRange);
        }
        self.set_folder_on_owned_tabs(window_id, window.workspace_id(), tabs, folder_id)
    }

    fn set_folder_on_owned_tabs(
        &mut self,
        window_id: WindowId,
        workspace: WorkspaceId,
        tabs: &[TabId],
        folder_id: Option<FolderId>,
    ) -> Result<(), BrowserError> {
        if let Some(id) = folder_id {
            self.folder_in(id, workspace)?;
        }
        let window = self
            .windows
            .get_mut(&window_id)
            .ok_or(BrowserError::WindowNotFound)?;
        // No fallible operation after the first placement changes.
        for &tab_id in tabs {
            if let Some(id) = folder_id {
                window.tab_folders.insert(tab_id, id);
            } else {
                window.tab_folders.remove(&tab_id);
            }
        }
        Ok(())
    }

    /// Whether this node is visible in the specified workspace tree. Only
    /// ancestors hide a row, so a collapsed folder can still be expanded.
    /// No cached visibility needs to be invalidated when moving a subtree.
    pub fn is_folder_visible(
        &self,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        id: FolderId,
    ) -> Result<bool, BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        let mut current = self.folder_in(id, workspace_id)?;
        while let Some(parent) = current.parent {
            current = self.folder_in(parent, workspace_id)?;
            if current.collapsed {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn set_folder_collapsed(
        &mut self,
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        collapsed: bool,
    ) -> Result<(), BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        let folder = self
            .folders
            .get_mut(&id)
            .ok_or(BrowserError::FolderNotFound)?;
        if folder.workspace_id != workspace_id {
            return Err(BrowserError::FolderWorkspaceMismatch);
        }
        folder.collapsed = collapsed;
        Ok(())
    }

    pub fn folder(&self, id: FolderId) -> Option<&Folder> {
        self.folders.get(&id)
    }

    /// Enumerate all nodes and parent links for this workspace. The iterator
    /// does not specify sibling order or expose folders in other workspaces.
    pub fn workspace_folders(
        &self,
        workspace_id: WorkspaceId,
    ) -> impl Iterator<Item = (FolderId, &Folder)> {
        self.folders.iter().filter_map(move |(&id, folder)| {
            (folder.workspace_id == workspace_id).then_some((id, folder))
        })
    }

    /// Direct children in display order. None selects roots. Unknown or
    /// mismatched workspace/parent pairs have no children.
    pub fn folder_children(
        &self,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
    ) -> &[FolderId] {
        self.folder_order
            .get(&(workspace_id, parent))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn check_workspace(
        &self,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    ) -> Result<(), BrowserError> {
        self.profile(profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        let workspace = self
            .workspace(workspace_id)
            .ok_or(BrowserError::WorkspaceNotFound)?;
        if workspace.profile_id() != profile_id {
            return Err(BrowserError::WorkspaceProfileMismatch);
        }
        Ok(())
    }

    pub(super) fn folder_in(
        &self,
        id: FolderId,
        workspace_id: WorkspaceId,
    ) -> Result<&Folder, BrowserError> {
        let folder = self.folder(id).ok_or(BrowserError::FolderNotFound)?;
        if folder.workspace_id != workspace_id {
            return Err(BrowserError::FolderWorkspaceMismatch);
        }
        Ok(folder)
    }

    pub(super) fn rename_folder(
        &mut self,
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        name: String,
    ) -> Result<(), BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        let folder = self
            .folders
            .get_mut(&id)
            .ok_or(BrowserError::FolderNotFound)?;
        if folder.workspace_id != workspace_id {
            return Err(BrowserError::FolderWorkspaceMismatch);
        }
        folder.name = normalized_name(name)?;
        Ok(())
    }

    pub(super) fn create_folder(
        &mut self,
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        name: String,
    ) -> Result<(), BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        if self.folders.contains_key(&id) || self.retired_folders.contains(&id) {
            return Err(BrowserError::DuplicateFolderId);
        }
        // A newly allocated ID cannot be an ancestor of an existing parent.
        if let Some(parent) = parent {
            self.folder_in(parent, workspace_id)?;
        }
        let name = normalized_name(name)?;
        self.folders.insert(
            id,
            Folder {
                collapsed: false,
                workspace_id,
                parent,
                name,
            },
        );
        self.folder_order
            .entry((workspace_id, parent))
            .or_default()
            .push(id);
        Ok(())
    }

    pub(super) fn remove_empty_folder(
        &mut self,
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    ) -> Result<(), BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        let parent = self.folder_in(id, workspace_id)?.parent;
        // Retained closed tabs still need their folder if the user restores them.
        if !self.folder_children(workspace_id, Some(id)).is_empty()
            || self.windows.values().any(|window| {
                window.workspace_id() == workspace_id
                    && window.tab_folders.values().any(|&folder| folder == id)
            })
        {
            return Err(BrowserError::FolderNotEmpty);
        }
        let key = (workspace_id, parent);
        let siblings = self
            .folder_order
            .get_mut(&key)
            .ok_or(BrowserError::FolderNotFound)?;
        let index = siblings
            .iter()
            .position(|&item| item == id)
            .ok_or(BrowserError::FolderNotFound)?;

        siblings.remove(index);
        if siblings.is_empty() {
            self.folder_order.remove(&key);
        }
        self.folders.remove(&id);
        self.retired_folders.insert(id);
        Ok(())
    }

    pub(super) fn move_folder(
        &mut self,
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
    ) -> Result<(), BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        let previous = self.folder_in(id, workspace_id)?.parent;
        if previous == parent {
            return Ok(());
        }

        self.check_folder_move_target(id, workspace_id, parent)?;
        let folder = self
            .folders
            .get_mut(&id)
            .ok_or(BrowserError::FolderNotFound)?;
        let key = (workspace_id, previous);
        let old = self
            .folder_order
            .get_mut(&key)
            .ok_or(BrowserError::FolderNotFound)?;
        let index = old
            .iter()
            .position(|&item| item == id)
            .ok_or(BrowserError::FolderNotFound)?;
        old.remove(index);
        if old.is_empty() {
            self.folder_order.remove(&key);
        }
        self.folder_order
            .entry((workspace_id, parent))
            .or_default()
            .push(id);
        folder.parent = parent;
        Ok(())
    }

    pub(super) fn move_folder_before(
        &mut self,
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        expected_parent: Option<FolderId>,
        parent: Option<FolderId>,
        before: FolderId,
    ) -> Result<(), BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        let previous = self.folder_in(id, workspace_id)?.parent;
        if id == before || previous != expected_parent || previous == parent {
            return Err(BrowserError::FolderParentMismatch);
        }
        if self.folder_in(before, workspace_id)?.parent != parent {
            return Err(BrowserError::FolderParentMismatch);
        }
        self.check_folder_move_target(id, workspace_id, parent)?;

        // The verified parents differ, so these two sibling lists are disjoint.
        let source_key = (workspace_id, previous);
        let target_key = (workspace_id, parent);
        let [Some(source), Some(target)] = self
            .folder_order
            .get_disjoint_mut([&source_key, &target_key])
        else {
            return Err(BrowserError::FolderNotFound);
        };
        let from = source
            .iter()
            .position(|&item| item == id)
            .ok_or(BrowserError::FolderNotFound)?;
        let to = target
            .iter()
            .position(|&item| item == before)
            .ok_or(BrowserError::FolderNotFound)?;
        let folder = self
            .folders
            .get_mut(&id)
            .ok_or(BrowserError::FolderNotFound)?;

        // No fallible checks remain. Descendants and tab placements keep their IDs.
        source.remove(from);
        target.insert(to, id);
        folder.parent = parent;
        if source.is_empty() {
            self.folder_order.remove(&source_key);
        }
        Ok(())
    }

    fn check_folder_move_target(
        &self,
        id: FolderId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
    ) -> Result<(), BrowserError> {
        // Walk upward before mutating, without recursion even for deep trees.
        let mut cursor = parent;
        while let Some(ancestor) = cursor {
            if ancestor == id {
                return Err(BrowserError::FolderCycle);
            }
            cursor = self.folder_in(ancestor, workspace_id)?.parent;
        }
        Ok(())
    }

    pub(super) fn reorder_folder(
        &mut self,
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        before: Option<FolderId>,
    ) -> Result<(), BrowserError> {
        self.check_workspace(profile_id, workspace_id)?;
        for candidate in [Some(id), before].into_iter().flatten() {
            if self.folder_in(candidate, workspace_id)?.parent != parent {
                return Err(BrowserError::FolderParentMismatch);
            }
        }
        let siblings = self
            .folder_order
            .get_mut(&(workspace_id, parent))
            .ok_or(BrowserError::FolderNotFound)?;
        let position = |target| {
            siblings
                .iter()
                .position(|&item| item == target)
                .ok_or(BrowserError::FolderNotFound)
        };
        let from = position(id)?;
        let to = before.map(position).transpose()?.unwrap_or(siblings.len());
        move_before(siblings, from, to);
        Ok(())
    }
}
