//! In-memory layout of open windows, not a persistent session format.
//! Capturing a layout does not authorize saving it or open any engine views.

use super::{BrowserError, BrowserEvent, BrowserState, ProfileId, TabId, WindowId, WorkspaceId};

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RestoreLayoutError {
    Domain(BrowserError),
    ProfileHasWindows(ProfileId),
    InvalidActiveTab(WindowId),
}

impl BrowserState {
    /// Restore open window metadata into an app-selected, registered profile.
    /// The profile must have no windows; workspaces must already be registered.
    /// On error, the entire state (including the tab ID allocator) is unchanged.
    /// This does not restore closed tabs, previous activation history, or views.
    pub fn restore_profile_layout(
        &mut self,
        profile_id: ProfileId,
        windows: &[WindowLayout],
    ) -> Result<(), RestoreLayoutError> {
        self.profile(profile_id)
            .ok_or(RestoreLayoutError::Domain(BrowserError::ProfileNotFound))?;
        if self.windows.values().any(|w| w.profile_id() == profile_id) {
            return Err(RestoreLayoutError::ProfileHasWindows(profile_id));
        }
        if windows.is_empty() {
            return Ok(());
        }

        let mut next = self.clone();
        let mut apply = |event| next.reduce(event).map_err(RestoreLayoutError::Domain);
        for window in windows {
            let window_id = window.id;
            let valid_active = match window.active_tab {
                Some(tab_id) => window.tabs.contains(&tab_id),
                None => window.tabs.is_empty(),
            };
            if !valid_active {
                return Err(RestoreLayoutError::InvalidActiveTab(window_id));
            }

            apply(BrowserEvent::WindowOpened {
                id: window_id,
                profile_id,
                workspace_id: window.workspace_id,
            })?;
            for &id in &window.tabs {
                apply(BrowserEvent::TabOpened { id, window_id })?;
            }
            if let Some(tab_id) = window.active_tab {
                apply(BrowserEvent::TabActivated { window_id, tab_id })?;
            }
        }
        *self = next;
        Ok(())
    }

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
