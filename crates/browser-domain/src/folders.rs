//! Workspace-local folder hierarchy. Only parent links are stored, so a move
//! changes one link and leaves all descendants attached to the same subtree.
use super::{BrowserError, BrowserState, FolderId, ProfileId, WorkspaceId, normalized_name};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Folder {
    workspace_id: WorkspaceId,
    parent: Option<FolderId>,
    name: String,
}

impl Folder {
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

impl BrowserState {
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

    fn folder_in(&self, id: FolderId, workspace_id: WorkspaceId) -> Result<&Folder, BrowserError> {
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
        if self.folders.contains_key(&id) {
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
                workspace_id,
                parent,
                name,
            },
        );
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
        self.folder_in(id, workspace_id)?;

        // Walk upward before mutating, without recursion even for deep trees.
        let mut cursor = parent;
        while let Some(ancestor) = cursor {
            if ancestor == id {
                return Err(BrowserError::FolderCycle);
            }
            cursor = self.folder_in(ancestor, workspace_id)?.parent;
        }
        self.folders
            .get_mut(&id)
            .ok_or(BrowserError::FolderNotFound)?
            .parent = parent;
        Ok(())
    }
}
