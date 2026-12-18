//! Lifecycle of private profile metadata owned by the in-memory model.
//! This does not close engine views or remove storage outside the model.

use std::collections::HashSet;

use super::{
    BrowserCommand, BrowserError, BrowserEvent, BrowserState, ProfileId, ProfileMode, WorkspaceId,
};

impl BrowserState {
    /// Create a new private profile, its first workspace and first model window
    /// as one operation. A failed step leaves the original state and allocators
    /// untouched. The returned events are for in-memory replay only.
    ///
    /// This does not launch a native window, create a view, or touch storage.
    pub fn create_first_private_window(
        &mut self,
        profile_id: ProfileId,
        profile_name: String,
        workspace_id: WorkspaceId,
        workspace_name: String,
    ) -> Result<Vec<BrowserEvent>, BrowserError> {
        let mut next = self.clone();
        let mut events = Vec::with_capacity(3);
        for command in [
            BrowserCommand::CreatePrivateProfile {
                id: profile_id,
                name: profile_name,
            },
            BrowserCommand::CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: workspace_name,
            },
            BrowserCommand::CreateWindow {
                profile_id,
                workspace_id,
            },
        ] {
            events.extend(next.dispatch(command)?);
        }
        *self = next;
        Ok(events)
    }

    /// Called only after a live window has been removed. The same reducer
    /// applies on replay; no independent cleanup event can remove a profile.
    pub(super) fn finish_private_profile_after_close(&mut self, profile_id: ProfileId) {
        if !self
            .profile(profile_id)
            .is_some_and(|profile| profile.mode() == ProfileMode::Private)
            || self
                .windows
                .values()
                .any(|window| window.profile_id() == profile_id)
        {
            return;
        }

        // Resolve ownership from workspaces, not from window or folder order.
        let owned: HashSet<_> = self
            .workspaces
            .iter()
            .filter_map(|(&id, workspace)| (workspace.profile_id() == profile_id).then_some(id))
            .collect();
        let retired_folders = &mut self.retired_folders;
        self.folders.retain(|&id, folder| {
            if owned.contains(&folder.workspace_id()) {
                // Do not keep the folder or any of its metadata beyond the ID.
                retired_folders.insert(id);
                false
            } else {
                true
            }
        });
        self.folder_order
            .retain(|(workspace, _), _| !owned.contains(workspace));
        for id in owned {
            if self.workspaces.remove(&id).is_some() {
                // Keep only the numeric identity for this runtime.
                self.retired_workspaces.insert(id);
            }
        }
        self.profiles.remove(&profile_id);
        self.retired_private_profiles.insert(profile_id);
    }
}
