//! In-memory layout of open windows, not a persistent session format.
//! Capturing a layout does not authorize saving it or open any engine views.

use super::registry::{Binding, EngineEpoch, Registry, RegistryError, ViewId};
use super::{BrowserError, BrowserEvent, BrowserState, ProfileId, TabId, WindowId, WorkspaceId};
use std::collections::HashSet;

/// An owned snapshot of one profile's open windows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileLayout {
    profile_id: ProfileId,
    windows: Vec<WindowLayout>,
}

/// Tab IDs and selection, without page data or view handles.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowLayout {
    pub id: WindowId,
    pub workspace_id: WorkspaceId,
    /// Strip order, not activation order.
    pub tabs: Vec<TabId>,
    pub active_tab: Option<TabId>,
    /// All open tabs, most recently active first. The first is `active_tab`.
    pub tab_recency: Vec<TabId>,
    /// Closed tab IDs, most recently closed first, scoped to this window.
    pub recently_closed: Vec<TabId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RestoreLayoutError {
    Domain(BrowserError),
    ProfileHasWindows(ProfileId),
    InvalidActiveTab(WindowId),
    InvalidTabRecency(WindowId),
    TooManyClosedTabs(WindowId),
}

impl WindowLayout {
    fn validate_tab_recency(&self) -> Result<(), RestoreLayoutError> {
        let valid_active = match self.active_tab {
            Some(tab_id) => self.tabs.contains(&tab_id),
            None => self.tabs.is_empty(),
        };
        if !valid_active {
            return Err(RestoreLayoutError::InvalidActiveTab(self.id));
        }

        let mut remaining: HashSet<_> = self.tabs.iter().copied().collect();
        if remaining.len() != self.tabs.len() {
            return Err(RestoreLayoutError::Domain(BrowserError::DuplicateTabId));
        }
        let valid_recency = self.tab_recency.first().copied() == self.active_tab
            && self.tab_recency.iter().all(|tab| remaining.remove(tab))
            && remaining.is_empty();
        if !valid_recency {
            return Err(RestoreLayoutError::InvalidTabRecency(self.id));
        }
        Ok(())
    }
}

impl BrowserState {
    /// Restore open window metadata into an app-selected, registered profile.
    /// The profile must have no windows; workspaces must already be registered.
    /// On error, the entire state (including the tab ID allocator) is unchanged.
    /// Strip and activation order are restored independently for open tabs.
    /// Recently closed IDs stay closed. No engine views are created.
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

        for window in windows {
            window.validate_tab_recency()?;
            if window.recently_closed.len() > super::RECENTLY_CLOSED_LIMIT {
                return Err(RestoreLayoutError::TooManyClosedTabs(window.id));
            }
        }

        let mut next = self.clone();
        let mut apply = |event| next.reduce(event).map_err(RestoreLayoutError::Domain);
        for window in windows {
            let window_id = window.id;
            apply(BrowserEvent::WindowOpened {
                id: window_id,
                profile_id,
                workspace_id: window.workspace_id,
            })?;
            // Reserve all IDs before closing any: the reducer rejects duplicates
            // and advances the allocator even for a window with no open tabs.
            for &id in window.tabs.iter().chain(&window.recently_closed) {
                apply(BrowserEvent::TabOpened { id, window_id })?;
            }
            // TabClosed prepends to the window's history.
            for &tab_id in window.recently_closed.iter().rev() {
                apply(BrowserEvent::TabClosed { window_id, tab_id })?;
            }
            // Activation events move a tab to the most recent end.
            for &tab_id in window.tab_recency.iter().rev() {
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
                tab_recency: window.tabs_by_recency().collect(),
                recently_closed: window.recently_closed().to_vec(),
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
    /// Use [`Self::lazy_candidates`] to check against live state before binding.
    pub fn active_tabs(&self) -> impl Iterator<Item = (WindowId, TabId)> + '_ {
        self.windows
            .iter()
            .filter_map(|window| window.active_tab.map(|tab_id| (window.id, tab_id)))
    }

    /// Recheck the snapshot's initial selection against a live model and its
    /// registry. Omit closed, background, reassigned and already bound tabs.
    /// No views are created or reserved. Use [`Self::bind_lazy_candidate`]
    /// to recheck the selected pair after any asynchronous work.
    pub fn lazy_candidates<'a>(
        &'a self,
        state: &'a BrowserState,
        registry: &'a Registry,
    ) -> impl Iterator<Item = (WindowId, TabId)> + 'a {
        self.windows.iter().filter_map(move |saved| {
            let tab = self.current_selection(state, saved)?;
            registry.for_tab(tab).is_none().then_some((saved.id, tab))
        })
    }

    fn current_selection(&self, state: &BrowserState, saved: &WindowLayout) -> Option<TabId> {
        let tab = saved.active_tab?;
        let window = state.window(saved.id)?;
        (window.profile_id() == self.profile_id
            && window.workspace_id() == saved.workspace_id
            && window.active_tab() == Some(tab))
        .then_some(tab)
    }

    /// Recheck and register a prepared view in one synchronous operation.
    /// Pass the original pair from [`Self::lazy_candidates`] and the engine
    /// epoch captured when starting the work, not the current selection/epoch.
    ///
    /// A replaced engine or mismatched selection returns [`RegistryError::Stale`].
    /// Existing mappings and requests are never replaced. The host still owns
    /// request cancellation and disposal of a rejected view.
    pub fn bind_lazy_candidate(
        &self,
        state: &BrowserState,
        registry: &mut Registry,
        epoch: EngineEpoch,
        candidate: (WindowId, TabId),
        view: ViewId,
    ) -> Result<Binding, RegistryError> {
        let (window_id, tab_id) = candidate;
        if registry.engine_epoch() != epoch {
            return Err(RegistryError::Stale);
        }
        let index = self
            .windows
            .binary_search_by_key(&window_id, |saved| saved.id)
            .map_err(|_| RegistryError::Stale)?;
        if self.current_selection(state, &self.windows[index]) != Some(tab_id) {
            return Err(RegistryError::Stale);
        }
        registry.bind(state, window_id, tab_id, view)
    }
}
