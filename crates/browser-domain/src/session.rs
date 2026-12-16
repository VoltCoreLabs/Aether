//! In-memory layout of open windows, not a persistent session format.
//! Capturing a layout does not authorize saving it or open any engine views.

use super::{BrowserError, BrowserState, ProfileId, TabId, WindowId, WorkspaceId};

/// An owned snapshot of one profile's open windows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileLayout {
    profile_id: ProfileId,
    windows: Vec<WindowLayout>,
}

/// Only the open tab IDs and selection, without page data or view handles.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowLayout {
    pub id: WindowId,
    pub workspace_id: WorkspaceId,
    /// Strip order, not activation order.
    pub tabs: Vec<TabId>,
    pub active_tab: Option<TabId>,
}

impl BrowserState {
    /// Capture one profile without borrowing the live model after this call.
    pub fn profile_layout(&self, profile_id: ProfileId) -> Result<ProfileLayout, BrowserError> {
        self.profile(profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        let mut windows: Vec<_> = self
            .windows
            .values()
            .filter(|window| window.profile_id() == profile_id)
            .map(|window| WindowLayout {
                id: window.id(),
                workspace_id: window.workspace_id(),
                tabs: window.tabs().to_vec(),
                active_tab: window.active_tab(),
            })
            .collect();
        windows.sort_unstable_by_key(|window| window.id);
        Ok(ProfileLayout {
            profile_id,
            windows,
        })
    }
}

impl ProfileLayout {
    pub fn profile_id(&self) -> ProfileId {
        self.profile_id
    }

    /// All windows in ascending ID order, including empty ones.
    pub fn windows(&self) -> &[WindowLayout] {
        &self.windows
    }

    /// Initial candidates for lazy loading: one tab per nonempty window.
    /// Recheck live ownership before binding a view if the model has changed.
    pub fn active_tabs(&self) -> impl Iterator<Item = (WindowId, TabId)> + '_ {
        self.windows
            .iter()
            .filter_map(|window| window.active_tab.map(|tab_id| (window.id, tab_id)))
    }
}
