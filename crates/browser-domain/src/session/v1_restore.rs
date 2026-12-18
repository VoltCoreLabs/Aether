//! Restore a validated v1 topology into an explicitly selected cold profile.

use std::collections::{BTreeMap, HashMap};

use super::{
    ProfileLayout, RestoreLayoutError, WindowLayout,
    codec::{SessionV1, WindowV1, WorkspaceAnchor},
    folder_layout::{FolderLayout, WorkspaceFolders},
};
use crate::{
    BrowserError, BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    profile_catalog::ProfileBindings, split::Split,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionV1RestoreError {
    UnverifiedBinding,
    DifferentStorage,
    AnchorSetMismatch,
    Workspace(BrowserError),
    TargetHasFolders(WorkspaceId),
    WindowIdExhausted,
    TabIdExhausted,
    FolderIdExhausted,
    InvalidReference,
    Restore(RestoreLayoutError),
}

impl BrowserState {
    /// Restore metadata, not native windows or views, into a cold target.
    ///
    /// The target must be an exactly bound live regular profile, already
    /// provisioned with precisely the snapshot's workspace keys, without
    /// windows or folder trees. Workspace names and runtime IDs do not prove
    /// identity. Decoding does not create a binding or a catalog key.
    ///
    /// Windows, tabs (including closed entries), and folders get fresh runtime
    /// IDs. The complete layout is applied atomically; on any error neither the
    /// model nor its ID allocators change.
    pub fn restore_session_v1(
        &mut self,
        bindings: &ProfileBindings,
        profile: ProfileId,
        session: &SessionV1,
    ) -> Result<(), SessionV1RestoreError> {
        let workspaces = cold_workspaces(self, bindings, profile, session)?;
        let layout = plan_layout(self, profile, workspaces, session)?;
        // The existing restore owns the one staged copy of BrowserState and
        // publishes it only after every event and association succeeds.
        self.restore_profile_snapshot(profile, &layout)
            .map_err(SessionV1RestoreError::Restore)
    }
}

fn cold_workspaces(
    state: &BrowserState,
    bindings: &ProfileBindings,
    profile: ProfileId,
    session: &SessionV1,
) -> Result<Vec<WorkspaceId>, SessionV1RestoreError> {
    use SessionV1RestoreError::{AnchorSetMismatch, TargetHasFolders, UnverifiedBinding};

    let storage = bindings
        .storage_id_in(state, profile)
        .ok_or(UnverifiedBinding)?;
    if storage != session.storage_id() {
        return Err(SessionV1RestoreError::DifferentStorage);
    }
    if state.windows.values().any(|w| w.profile_id() == profile) {
        return Err(SessionV1RestoreError::Restore(
            RestoreLayoutError::ProfileHasWindows(profile),
        ));
    }
    let live = state
        .profile(profile)
        .ok_or(UnverifiedBinding)?
        .workspace_ids();
    if live.len() != session.workspaces().len() {
        return Err(AnchorSetMismatch);
    }

    // Only the current reducer-owned catalog pairs are evidence. A snapshot
    // cannot bring back a retired key or assign one to a similarly named
    // workspace, even if the workspace count has not changed.
    let mut by_key = HashMap::with_capacity(live.len());
    for &id in live {
        let (owner, key) = state
            .workspace_catalog_anchor(bindings, profile, id)
            .map_err(SessionV1RestoreError::Workspace)?
            .ok_or(AnchorSetMismatch)?;
        let anchor = WorkspaceAnchor::new(key.get()).ok_or(AnchorSetMismatch)?;
        if owner != storage || by_key.insert(anchor, id).is_some() {
            return Err(AnchorSetMismatch);
        }
    }
    let ordered = session
        .workspaces()
        .iter()
        .map(|space| by_key.remove(&space.anchor).ok_or(AnchorSetMismatch))
        .collect::<Result<Vec<_>, _>>()?;
    for &id in &ordered {
        // v1 folder indices carry no identity for an existing live folder.
        if !state.folder_children(id, None).is_empty() {
            return Err(TargetHasFolders(id));
        }
    }
    Ok(ordered)
}

/// Scratch cursors only; the normal reducers advance the actual high-water
/// marks on their staged state. Include retired folders in their namespace.
struct RestoreIds {
    window: u64,
    tab: u64,
    folder: u64,
}

impl RestoreIds {
    fn window(&mut self) -> Result<WindowId, SessionV1RestoreError> {
        advance(&mut self.window)
            .and_then(WindowId::new)
            .ok_or(SessionV1RestoreError::WindowIdExhausted)
    }

    fn tab(&mut self) -> Result<TabId, SessionV1RestoreError> {
        advance(&mut self.tab)
            .and_then(TabId::new)
            .ok_or(SessionV1RestoreError::TabIdExhausted)
    }

    fn folder(&mut self) -> Result<FolderId, SessionV1RestoreError> {
        advance(&mut self.folder)
            .and_then(FolderId::new)
            .ok_or(SessionV1RestoreError::FolderIdExhausted)
    }
}

fn advance(last: &mut u64) -> Option<u64> {
    let next = last.checked_add(1)?;
    *last = next;
    Some(next)
}

fn plan_layout(
    state: &BrowserState,
    profile_id: ProfileId,
    workspace_ids: Vec<WorkspaceId>,
    session: &SessionV1,
) -> Result<ProfileLayout, SessionV1RestoreError> {
    let mut ids = RestoreIds {
        window: state.highest_window_id.map_or(0, WindowId::get),
        tab: state.highest_tab_id.map_or(0, TabId::get),
        folder: state
            .folders
            .keys()
            .chain(&state.retired_folders)
            .copied()
            .map(FolderId::get)
            .max()
            .unwrap_or(0),
    };

    let mut folders = WorkspaceFolders::default();
    let mut positions = Vec::with_capacity(workspace_ids.len());
    for (workspace, wire) in workspace_ids.iter().copied().zip(session.workspaces()) {
        let mut order = Vec::with_capacity(wire.folders.len());
        let mut tree = Vec::with_capacity(wire.folders.len());
        for folder in &wire.folders {
            let parent = folder_at(&order, folder.parent)?;
            let id = ids.folder()?;
            tree.push(FolderLayout {
                id,
                parent,
                name: folder.name.clone(),
                collapsed: folder.collapsed,
            });
            order.push(id);
        }
        folders.insert_tree(workspace, tree);
        positions.push(order);
    }

    let mut layout = ProfileLayout {
        profile_id,
        windows: Vec::with_capacity(session.windows().len()),
        workspace_ids,
        splits: BTreeMap::new(),
        folders,
        tab_folders: BTreeMap::new(),
    };
    for wire in session.windows() {
        plan_window(wire, &positions, &mut ids, &mut layout)?;
    }
    Ok(layout)
}

fn plan_window(
    wire: &WindowV1,
    positions: &[Vec<FolderId>],
    ids: &mut RestoreIds,
    layout: &mut ProfileLayout,
) -> Result<(), SessionV1RestoreError> {
    use SessionV1RestoreError::InvalidReference;

    let workspace_id = at(&layout.workspace_ids, wire.workspace_index)?;
    let folder_ids = positions
        .get(wire.workspace_index)
        .ok_or(InvalidReference)?;
    let id = ids.window()?;
    let tabs = (0..wire.tab_folders.len())
        .map(|_| ids.tab())
        .collect::<Result<Vec<_>, _>>()?;
    let recently_closed = (0..wire.closed_tab_folders.len())
        .map(|_| ids.tab())
        .collect::<Result<Vec<_>, _>>()?;
    let tab_recency = wire
        .mru
        .iter()
        .map(|&position| at(&tabs, position))
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(pair) = wire.split {
        let split = Split::new(
            [at(&tabs, pair.tabs[0])?, at(&tabs, pair.tabs[1])?],
            pair.axis,
            pair.first_percent,
        )
        .ok_or(InvalidReference)?;
        layout.splits.insert(id, split);
    }

    let mut placements = BTreeMap::new();
    for (&tab, &folder) in tabs
        .iter()
        .zip(&wire.tab_folders)
        .chain(recently_closed.iter().zip(&wire.closed_tab_folders))
    {
        if let Some(folder) = folder_at(folder_ids, folder)? {
            placements.insert(tab, folder);
        }
    }
    if !placements.is_empty() {
        layout.tab_folders.insert(id, placements);
    }
    layout.windows.push(WindowLayout {
        id,
        workspace_id,
        tabs,
        active_tab: tab_recency.first().copied(),
        tab_recency,
        recently_closed,
    });
    Ok(())
}

fn folder_at(
    ids: &[FolderId],
    position: Option<usize>,
) -> Result<Option<FolderId>, SessionV1RestoreError> {
    position.map(|index| at(ids, index)).transpose()
}

fn at<T: Copy>(sequence: &[T], index: usize) -> Result<T, SessionV1RestoreError> {
    sequence
        .get(index)
        .copied()
        .ok_or(SessionV1RestoreError::InvalidReference)
}
