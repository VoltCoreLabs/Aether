//! Read-only contextual lookup for open tabs. No page data or search index.
use std::collections::HashMap;

use super::{
    BrowserError, BrowserState, BrowserWindow, FolderId, ProfileId, ProfileMode, TabId, WindowId,
    WorkspaceId,
};

/// The current model location of an open tab. This is not an activation token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TabContextHit {
    pub workspace_id: WorkspaceId,
    pub window_id: WindowId,
    pub tab_id: TabId,
    pub folder_id: Option<FolderId>,
}

impl BrowserState {
    /// Find open tabs by their workspace or direct folder name in the
    /// caller-selected regular profile. Page titles and URLs are not searched.
    /// The trimmed query is compared as a lowercase substring; blank input
    /// returns no results. Results follow workspace display order, ascending
    /// window ID and then strip order, not activation order.
    pub fn find_open_tabs_by_context(
        &self,
        profile_id: ProfileId,
        query: &str,
    ) -> Result<Vec<TabContextHit>, BrowserError> {
        let profile = self
            .profile(profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        if profile.mode() != ProfileMode::Regular {
            return Err(BrowserError::PrivateProfile);
        }
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let mut by_workspace: HashMap<WorkspaceId, Vec<&BrowserWindow>> = HashMap::new();
        for window in self
            .windows
            .values()
            .filter(|window| window.profile_id() == profile_id)
        {
            by_workspace
                .entry(window.workspace_id())
                .or_default()
                .push(window);
        }
        let mut hits = Vec::new();
        for &workspace_id in profile.workspace_ids() {
            let Some(mut windows) = by_workspace.remove(&workspace_id) else {
                continue;
            };
            let workspace = self
                .workspace(workspace_id)
                .ok_or(BrowserError::WorkspaceNotFound)?;
            if workspace.profile_id() != profile_id {
                return Err(BrowserError::WorkspaceProfileMismatch);
            }
            let workspace_matches = workspace.name().to_lowercase().contains(&needle);
            windows.sort_unstable_by_key(|window| window.id());
            for window in windows {
                // Strip order includes only open tabs, not the closed entries
                // that may also have a retained folder association.
                for &tab_id in window.tabs() {
                    let folder = window.tab_folder(tab_id).and_then(|id| {
                        self.folder(id)
                            .filter(|folder| folder.workspace_id() == workspace_id)
                            .map(|folder| (id, folder))
                    });
                    if workspace_matches
                        || folder.is_some_and(|(_, folder)| {
                            folder.name().to_lowercase().contains(&needle)
                        })
                    {
                        hits.push(TabContextHit {
                            workspace_id,
                            window_id: window.id(),
                            tab_id,
                            folder_id: folder.map(|(id, _)| id),
                        });
                    }
                }
            }
        }
        Ok(hits)
    }
}
