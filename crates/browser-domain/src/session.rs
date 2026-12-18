//! In-memory layout of open windows, not a persistent session format.
//! Capturing a layout does not authorize saving it or open any engine views.

use super::registry::{Binding, EngineEpoch, Registry, RegistryError, ViewId};
use super::split::Split;
use super::{
    BrowserError, BrowserEvent, BrowserState, FolderId, Profile, ProfileId, ProfileMode, TabId,
    WindowId, WorkspaceId,
};
use std::{
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

mod bound;
pub mod codec;
mod folder_layout;
mod v1_restore;

use folder_layout::WorkspaceFolders;

pub use bound::{BoundLayoutError, BoundProfileLayout};
pub use v1_restore::SessionV1RestoreError;

/// One in-process preparation for a particular tab opening and engine.
/// Keep it with the asynchronous work. Drop it to abandon that preparation.
#[derive(Debug)]
pub struct LazyBindingRequest {
    window: WindowId,
    tab: TabId,
    epoch: EngineEpoch,
    target: LazyBindingTarget,
    key: Arc<()>,
}

#[derive(Debug)]
struct LazyBindingTarget {
    opening: Arc<()>,
    peer: Option<PeerDependency>,
}

#[derive(Debug)]
struct PeerDependency {
    split: Split,
    active_binding: Binding,
    active_opening: Arc<()>,
}

impl LazyBindingTarget {
    fn matches(&self, current: &Self) -> bool {
        Arc::ptr_eq(&self.opening, &current.opening)
            && match (&self.peer, &current.peer) {
                (None, None) => true,
                (Some(saved), Some(live)) => {
                    saved.split == live.split
                        && saved.active_binding == live.active_binding
                        && Arc::ptr_eq(&saved.active_opening, &live.active_opening)
                }
                _ => false,
            }
    }
}

/// An owned snapshot of one profile's open windows and workspace folder trees.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileLayout {
    profile_id: ProfileId,
    windows: Vec<WindowLayout>,
    workspace_ids: Vec<WorkspaceId>,
    // Only the full snapshot owns this metadata. WindowLayout remains a
    // windows-only input and cannot supply a pair from a different profile.
    splits: BTreeMap<WindowId, Split>,
    folders: WorkspaceFolders,
    tab_folders: BTreeMap<WindowId, BTreeMap<TabId, FolderId>>,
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
    ProfileMismatch,
    WorkspaceSetMismatch(ProfileId),
    FolderLayoutConflict(WorkspaceId),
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
    fn snapshot_profile(&self, id: ProfileId) -> Result<&Profile, BrowserError> {
        let profile = self.profile(id).ok_or(BrowserError::ProfileNotFound)?;
        if profile.mode() != ProfileMode::Regular {
            return Err(BrowserError::PrivateProfile);
        }
        Ok(profile)
    }

    /// Restore open window metadata into an app-selected, registered regular profile.
    /// The profile must have no windows; workspaces must already be registered.
    /// On error, the entire state (including the tab ID allocator) is unchanged.
    /// Strip and activation order are restored independently for open tabs.
    /// Recently closed IDs stay closed. No engine views are created.
    /// Existing folders and workspace order are unchanged; no pane pairs or
    /// tab folder associations are inferred.
    /// For a full [`ProfileLayout`]
    /// use [`Self::restore_profile_snapshot`] instead.
    pub fn restore_profile_layout(
        &mut self,
        profile_id: ProfileId,
        windows: &[WindowLayout],
    ) -> Result<(), RestoreLayoutError> {
        self.restore_layout(profile_id, windows, None)
    }

    /// Atomically restore windows, workspace display order and captured folder
    /// trees for the selected regular profile. It must have no windows and exactly
    /// the same registered workspace IDs. Workspaces are never created, removed
    /// or renamed. A captured tree is restored into an empty workspace or kept
    /// unchanged if identical; a different existing tree is rejected. Workspaces
    /// without captured folders are left alone.
    /// Configured splits (including hidden pairs) are restored with their tabs
    /// without changing activation history or loading another view. Explicit
    /// folder placement for open and recently closed tabs is preserved.
    pub fn restore_profile_snapshot(
        &mut self,
        profile_id: ProfileId,
        snapshot: &ProfileLayout,
    ) -> Result<(), RestoreLayoutError> {
        if profile_id != snapshot.profile_id {
            return Err(RestoreLayoutError::ProfileMismatch);
        }
        self.restore_layout(profile_id, snapshot.windows(), Some(snapshot))
    }

    fn restore_layout(
        &mut self,
        profile_id: ProfileId,
        windows: &[WindowLayout],
        snapshot: Option<&ProfileLayout>,
    ) -> Result<(), RestoreLayoutError> {
        let profile = self
            .snapshot_profile(profile_id)
            .map_err(RestoreLayoutError::Domain)?;
        if self.windows.values().any(|w| w.profile_id() == profile_id) {
            return Err(RestoreLayoutError::ProfileHasWindows(profile_id));
        }
        let reorder = snapshot
            .map(ProfileLayout::workspace_ids)
            .filter(|ids| *ids != profile.workspace_ids());
        let has_folders = snapshot.is_some_and(|layout| !layout.folders.is_empty());
        if windows.is_empty() && reorder.is_none() && !has_folders {
            return Ok(());
        }
        if let Some(ids) = reorder {
            let mut remaining: HashSet<_> = profile.workspace_ids().iter().copied().collect();
            if ids.len() != remaining.len() || !ids.iter().all(|id| remaining.remove(id)) {
                return Err(RestoreLayoutError::WorkspaceSetMismatch(profile_id));
            }
        }

        for window in windows {
            window.validate_tab_recency()?;
            if window.recently_closed.len() > super::RECENTLY_CLOSED_LIMIT {
                return Err(RestoreLayoutError::TooManyClosedTabs(window.id));
            }
        }

        let mut next = self.clone();
        if let Some(ids) = reorder {
            next.profiles
                .get_mut(&profile_id)
                .ok_or(RestoreLayoutError::Domain(BrowserError::ProfileNotFound))?
                .workspace_ids
                .copy_from_slice(ids);
        }
        for window in windows {
            let mut apply = |event| next.reduce(event).map_err(RestoreLayoutError::Domain);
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
            if let Some(&pair) = snapshot.and_then(|layout| layout.splits.get(&window_id)) {
                apply(BrowserEvent::SplitSet {
                    window_id,
                    split: Some(pair),
                })?;
            }
            // Validation proved that recency is a permutation of the open IDs.
            // Reuse the staged window's buffer in oldest-first order instead
            // of scanning it once per activation. The live state is untouched.
            let restored = next
                .windows
                .get_mut(&window_id)
                .ok_or(RestoreLayoutError::Domain(BrowserError::WindowNotFound))?;
            restored.mru.clear();
            restored
                .mru
                .extend(window.tab_recency.iter().rev().copied());
        }
        if let Some(snapshot) = snapshot {
            snapshot.folders.restore_into(&mut next, profile_id)?;
            snapshot.restore_tab_folders_into(&mut next)?;
        }
        *self = next;
        Ok(())
    }

    /// Capture one regular profile without borrowing the live model after this call.
    /// Private profiles are rejected, including when they have no windows.
    pub fn profile_layout(&self, profile_id: ProfileId) -> Result<ProfileLayout, BrowserError> {
        let profile = self.snapshot_profile(profile_id)?;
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
        let splits = windows
            .iter()
            .filter_map(|window| Some((window.id, self.window(window.id)?.split()?)))
            .collect();
        let tab_folders = windows
            .iter()
            .filter_map(|layout| {
                let window = self.window(layout.id)?;
                (!window.tab_folders.is_empty()).then(|| (layout.id, window.tab_folders.clone()))
            })
            .collect();
        Ok(ProfileLayout {
            profile_id,
            splits,
            tab_folders,
            workspace_ids: profile.workspace_ids().to_vec(),
            folders: WorkspaceFolders::capture(self, profile.workspace_ids())?,
            windows,
        })
    }
}

impl ProfileLayout {
    // Apply only to the staged restore, after windows and folders both exist.
    fn restore_tab_folders_into(&self, next: &mut BrowserState) -> Result<(), RestoreLayoutError> {
        for (&window_id, associations) in &self.tab_folders {
            let window = next
                .window(window_id)
                .ok_or(RestoreLayoutError::Domain(BrowserError::WindowNotFound))?;
            if window.profile_id() != self.profile_id {
                return Err(RestoreLayoutError::ProfileMismatch);
            }
            let tabs: HashSet<_> = window
                .tabs()
                .iter()
                .chain(window.recently_closed())
                .copied()
                .collect();
            for (&tab_id, &folder_id) in associations {
                if !tabs.contains(&tab_id) {
                    return Err(RestoreLayoutError::Domain(BrowserError::TabNotInWindow));
                }
                next.folder_in(folder_id, window.workspace_id())
                    .map_err(RestoreLayoutError::Domain)?;
            }
            next.windows
                .get_mut(&window_id)
                .ok_or(RestoreLayoutError::Domain(BrowserError::WindowNotFound))?
                .tab_folders
                .clone_from(associations);
        }
        Ok(())
    }

    pub fn profile_id(&self) -> ProfileId {
        self.profile_id
    }

    /// Workspace display order, including workspaces without any open window.
    pub fn workspace_ids(&self) -> &[WorkspaceId] {
        &self.workspace_ids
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

    /// Recheck the snapshot against the live model and registry. Offer the
    /// active unbound tab first, then its unbound saved peer only while the
    /// exact saved split is visible and the active binding is live. A window
    /// supplies at most one candidate. Hidden or already bound views are
    /// skipped. Call [`Self::begin_lazy_binding`] before scheduling work.
    pub fn lazy_candidates<'a>(
        &'a self,
        state: &'a BrowserState,
        registry: &'a Registry,
    ) -> impl Iterator<Item = (WindowId, TabId)> + 'a {
        self.windows.iter().filter_map(move |saved| {
            let active = self.current_selection(state, saved)?;
            if registry.for_tab(active).is_none() {
                return Some((saved.id, active));
            }
            let (peer, _, _) = self.visible_peer(state, registry, saved, active)?;
            registry.for_tab(peer).is_none().then_some((saved.id, peer))
        })
    }

    fn current_selection(&self, state: &BrowserState, saved: &WindowLayout) -> Option<TabId> {
        state.snapshot_profile(self.profile_id).ok()?;
        let tab = saved.active_tab?;
        let window = state.window(saved.id)?;
        (window.profile_id() == self.profile_id
            && window.workspace_id() == saved.workspace_id
            && window.active_tab() == Some(tab))
        .then_some(tab)
    }

    // The snapshot's active tab has already been checked by current_selection.
    fn visible_peer(
        &self,
        state: &BrowserState,
        registry: &Registry,
        saved: &WindowLayout,
        active: TabId,
    ) -> Option<(TabId, Split, Binding)> {
        let split = *self.splits.get(&saved.id)?;
        if state.window(saved.id)?.visible_layout()?.split() != Some(split) {
            return None;
        }
        let tabs = split.tabs();
        let active_pane = tabs.iter().position(|&tab| tab == active)?;
        let binding = registry.visible_binding(state, saved.id, active_pane)?;
        Some((tabs[1 - active_pane], split, binding))
    }

    fn lazy_target(
        &self,
        state: &BrowserState,
        registry: &Registry,
        window: WindowId,
        tab: TabId,
    ) -> Result<LazyBindingTarget, RegistryError> {
        let index = self
            .windows
            .binary_search_by_key(&window, |saved| saved.id)
            .map_err(|_| RegistryError::Stale)?;
        let saved = &self.windows[index];
        let active = self
            .current_selection(state, saved)
            .ok_or(RegistryError::Stale)?;
        let peer = if tab == active {
            None
        } else {
            let (peer, split, active_binding) = self
                .visible_peer(state, registry, saved, active)
                .ok_or(RegistryError::Stale)?;
            if peer != tab {
                return Err(RegistryError::Stale);
            }
            Some(PeerDependency {
                split,
                active_binding,
                active_opening: state
                    .tab(active)
                    .ok_or(RegistryError::Stale)?
                    .opening
                    .clone(),
            })
        };
        Ok(LazyBindingTarget {
            opening: state.tab(tab).ok_or(RegistryError::Stale)?.opening.clone(),
            peer,
        })
    }

    /// Start a preparation for a pair returned by [`Self::lazy_candidates`].
    /// Only a successful start supersedes the prior request for that window.
    pub fn begin_lazy_binding(
        &self,
        state: &BrowserState,
        registry: &mut Registry,
        (window, tab): (WindowId, TabId),
    ) -> Result<LazyBindingRequest, RegistryError> {
        let target = self.lazy_target(state, registry, window, tab)?;
        let key = registry.begin_lazy(window, tab)?;
        Ok(LazyBindingRequest {
            window,
            tab,
            epoch: registry.engine_epoch(),
            target,
            key,
        })
    }

    /// Register the prepared view only if the request, opening, selection
    /// and engine are still current. For a peer, the original visible split
    /// and active opening and binding must also match. Equality of layout
    /// values is not proof that no intermediate layout was shown.
    /// A successful bind consumes the request, even if the view is later
    /// detached. Errors leave the registry unchanged; the host must dispose
    /// of rejected views.
    pub fn bind_lazy_candidate(
        &self,
        state: &BrowserState,
        registry: &mut Registry,
        request: &LazyBindingRequest,
        view: ViewId,
    ) -> Result<Binding, RegistryError> {
        if registry.engine_epoch() != request.epoch
            || !registry.is_current_lazy(request.window, &request.key)
            || !request.target.matches(&self.lazy_target(
                state,
                registry,
                request.window,
                request.tab,
            )?)
        {
            return Err(RegistryError::Stale);
        }
        registry.bind(state, request.window, request.tab, view)
    }
}
