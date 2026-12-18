//! Folder metadata carried by the existing in-memory profile snapshot.

use std::collections::BTreeMap;

use super::RestoreLayoutError;
use crate::{BrowserError, BrowserEvent, BrowserState, FolderId, ProfileId, WorkspaceId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct FolderLayout {
    pub(super) id: FolderId,
    pub(super) parent: Option<FolderId>,
    pub(super) name: String,
    pub(super) collapsed: bool,
}

/// Only nonempty workspace trees are captured. Within each tree, parents
/// precede children and siblings are in display order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct WorkspaceFolders(BTreeMap<WorkspaceId, Vec<FolderLayout>>);

impl WorkspaceFolders {
    pub(super) fn insert_tree(&mut self, id: WorkspaceId, tree: Vec<FolderLayout>) {
        if !tree.is_empty() {
            self.0.insert(id, tree);
        }
    }

    pub(super) fn capture(
        state: &BrowserState,
        workspace_ids: &[WorkspaceId],
    ) -> Result<Self, BrowserError> {
        let mut trees = BTreeMap::new();
        for &workspace_id in workspace_ids {
            let tree = capture_tree(state, workspace_id)?;
            if !tree.is_empty() {
                trees.insert(workspace_id, tree);
            }
        }
        Ok(Self(trees))
    }

    pub(super) fn entries(
        &self,
        workspace_id: WorkspaceId,
    ) -> impl ExactSizeIterator<Item = (FolderId, Option<FolderId>, &str, bool)> {
        self.0
            .get(&workspace_id)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|folder| {
                (
                    folder.id,
                    folder.parent,
                    folder.name.as_str(),
                    folder.collapsed,
                )
            })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Apply only to the staging copy used by the regular profile restore.
    pub(super) fn restore_into(
        &self,
        next: &mut BrowserState,
        profile_id: ProfileId,
    ) -> Result<(), RestoreLayoutError> {
        for (&workspace_id, saved) in &self.0 {
            let existing = capture_tree(next, workspace_id).map_err(RestoreLayoutError::Domain)?;
            if !existing.is_empty() {
                if &existing != saved {
                    return Err(RestoreLayoutError::FolderLayoutConflict(workspace_id));
                }
                continue;
            }
            for folder in saved {
                next.reduce(BrowserEvent::FolderCreated {
                    id: folder.id,
                    profile_id,
                    workspace_id,
                    parent: folder.parent,
                    name: folder.name.clone(),
                })
                .map_err(RestoreLayoutError::Domain)?;
                if folder.collapsed {
                    next.reduce(BrowserEvent::FolderCollapseSet {
                        id: folder.id,
                        profile_id,
                        workspace_id,
                        collapsed: true,
                    })
                    .map_err(RestoreLayoutError::Domain)?;
                }
            }
        }
        Ok(())
    }
}

fn capture_tree(
    state: &BrowserState,
    workspace_id: WorkspaceId,
) -> Result<Vec<FolderLayout>, BrowserError> {
    let mut pending: Vec<_> = state
        .folder_children(workspace_id, None)
        .iter()
        .rev()
        .copied()
        .collect();
    let mut ordered = Vec::new();
    while let Some(id) = pending.pop() {
        let folder = state.folder(id).ok_or(BrowserError::FolderNotFound)?;
        if folder.workspace_id() != workspace_id {
            return Err(BrowserError::FolderWorkspaceMismatch);
        }
        ordered.push(FolderLayout {
            id,
            parent: folder.parent(),
            name: folder.name().into(),
            collapsed: folder.is_collapsed(),
        });
        pending.extend(
            state
                .folder_children(workspace_id, Some(id))
                .iter()
                .rev()
                .copied(),
        );
    }
    Ok(ordered)
}
