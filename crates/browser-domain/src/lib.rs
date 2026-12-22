#![doc = include_str!("../README.md")]

pub mod network_destination;
pub mod profile_catalog;
use profile_storage_id::ProfileStorageId;
mod sidebar_tabs;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    num::{NonZeroU64, NonZeroU128},
};

macro_rules! id_type {
    ($name:ident) => {
        /// Typed identifier; zero is reserved.
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub struct $name(NonZeroU64);

        impl $name {
            pub fn new(value: u64) -> Option<Self> {
                NonZeroU64::new(value).map(Self)
            }

            pub fn get(self) -> u64 {
                self.0.get()
            }
        }
    };
}

id_type!(FolderId);
id_type!(TabId);
id_type!(ProfileId);
id_type!(WorkspaceId);
id_type!(WindowId);

const RECENTLY_CLOSED_LIMIT: usize = 20;

/// Immutable profile-level policy for storage bindings and session snapshots.
/// This is not a guarantee of engine isolation or filesystem cleanup.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileMode {
    Regular,
    Private,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    id: ProfileId,
    mode: ProfileMode,
    // Use pointer identity for live bindings, not value equality. Like Tab,
    // this stays equal across independent replays for domain comparisons.
    // State clones retain the opening of profiles already present.
    opening: std::sync::Arc<()>,
    workspace_ids: Vec<WorkspaceId>,
    // A runtime ownership claim, not a replacement for ProfileBindings.
    workspace_catalog_owner: Option<ProfileStorageId>,
    essentials: Vec<essentials::Essential>,
    name: String,
}

impl Profile {
    pub fn mode(&self) -> ProfileMode {
        self.mode
    }

    /// Workspace display order within this profile. New workspaces append.
    pub fn workspace_ids(&self) -> &[WorkspaceId] {
        &self.workspace_ids
    }

    pub fn id(&self) -> ProfileId {
        self.id
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Workspace {
    id: WorkspaceId,
    profile_id: ProfileId,
    name: String,
    issued_anchor: Option<(ProfileStorageId, NonZeroU128)>,
}

impl Workspace {
    pub fn id(&self) -> WorkspaceId {
        self.id
    }

    pub fn profile_id(&self) -> ProfileId {
        self.profile_id
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrowserWindow {
    id: WindowId,
    profile_id: ProfileId,
    workspace_id: WorkspaceId,
    tabs: Vec<TabId>,
    split: Option<split::Split>,
    mru: Vec<TabId>,
    closed: Vec<TabId>,
    // Live and still-restorable closed tabs share the window's placement map.
    tab_folders: BTreeMap<TabId, FolderId>,
}

impl BrowserWindow {
    /// Most recently closed first, scoped to this window.
    pub fn recently_closed(&self) -> &[TabId] {
        &self.closed
    }

    pub fn id(&self) -> WindowId {
        self.id
    }

    pub fn profile_id(&self) -> ProfileId {
        self.profile_id
    }

    pub fn workspace_id(&self) -> WorkspaceId {
        self.workspace_id
    }

    pub fn tabs(&self) -> &[TabId] {
        &self.tabs
    }

    /// Inclusive multi-selection range in current strip order, even when
    /// selecting backwards. Both endpoints must still be open in this window.
    /// This does not activate a tab or change the selection.
    pub fn tab_range(&self, anchor: TabId, target: TabId) -> Option<&[TabId]> {
        let position = |id| self.tabs.iter().position(|&tab| tab == id);
        let a = position(anchor)?;
        let b = position(target)?;
        Some(&self.tabs[a.min(b)..=a.max(b)])
    }

    /// Open tabs from most to least recently active in this window.
    /// The first item is the active tab. Strip order is available via [`Self::tabs`].
    pub fn tabs_by_recency(
        &self,
    ) -> impl DoubleEndedIterator<Item = TabId> + ExactSizeIterator + '_ {
        self.mru.iter().rev().copied()
    }

    pub fn active_tab(&self) -> Option<TabId> {
        self.mru.last().copied()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tab {
    id: TabId,
    window_id: WindowId,
    // Address identity distinguishes two openings, not their replayable
    // metadata. Cloning the state keeps existing openings intact.
    opening: std::sync::Arc<()>,
}

impl Tab {
    fn opened(id: TabId, window_id: WindowId) -> Self {
        Self {
            id,
            window_id,
            opening: std::sync::Arc::new(()),
        }
    }

    pub fn id(&self) -> TabId {
        self.id
    }

    pub fn window_id(&self) -> WindowId {
        self.window_id
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BrowserCommand {
    CreateProfile {
        id: ProfileId,
        name: String,
    },
    /// Create an in-memory profile ineligible for persistent bindings or snapshots.
    CreatePrivateProfile {
        id: ProfileId,
        name: String,
    },
    /// Remove an owned workspace only if it has no live windows or folders.
    RemoveEmptyWorkspace {
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    CreateWorkspace {
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
    },
    /// Rename an existing workspace of the supplied profile, preserving its ID.
    RenameWorkspace {
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
    },
    /// Open with an ID greater than any previously opened in this state.
    /// The allocated ID is returned in [`BrowserEvent::TabOpened`].
    CreateTab {
        window_id: WindowId,
    },
    /// Allocate an ID above every window previously opened in this state.
    /// The new ID is returned in [`BrowserEvent::WindowOpened`].
    CreateWindow {
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    /// Window IDs are single-use for the lifetime of this state, even after close.
    OpenWindow {
        id: WindowId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    /// Remove window-local metadata. The host owns view teardown and must
    /// detach any retained bindings separately; this does not close OS windows.
    CloseWindow {
        window_id: WindowId,
    },
    /// Move the exact nonempty selection from [`BrowserWindow::tab_range`]
    /// before a tab in its own window, or to the end with `None`. The IDs
    /// must still be contiguous in strip order. An anchor inside the selected
    /// range leaves the order unchanged.
    MoveTabRange {
        window_id: WindowId,
        tabs: Vec<TabId>,
        before: Option<TabId>,
    },
    /// Move a tab before another in its window, or to the end with `None`.
    /// Moving a tab before itself leaves the order unchanged.
    MoveTab {
        window_id: WindowId,
        tab_id: TabId,
        before: Option<TabId>,
    },
    /// Move a workspace before another in its profile or to the end with None.
    /// This does not switch the workspace of any window.
    MoveWorkspace {
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        before: Option<WorkspaceId>,
    },
    OpenTab {
        id: TabId,
        window_id: WindowId,
    },
    CloseTab {
        window_id: WindowId,
        tab_id: TabId,
    },
    /// Close the exact nonempty selection from [`BrowserWindow::tab_range`]
    /// in one operation. The IDs must still be contiguous in strip order.
    /// For closed history, the last ID in that order is the most recent.
    /// The caller still owns native view teardown, as for [`Self::CloseTab`].
    CloseTabRange {
        window_id: WindowId,
        tabs: Vec<TabId>,
    },
    RestoreClosedTab {
        window_id: WindowId,
        tab_id: TabId,
    },
    ActivateTab {
        window_id: WindowId,
        tab_id: TabId,
    },
    /// Change the display name without moving the folder or its descendants.
    RenameFolder {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        name: String,
    },
    /// Create a folder in an existing workspace. None denotes a root folder.
    CreateFolder {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        name: String,
    },
    /// Place a live tab in a folder in its window's workspace, or on the root.
    /// Strip order, activation and engine bindings are not affected.
    SetTabFolder {
        window_id: WindowId,
        tab_id: TabId,
        folder_id: Option<FolderId>,
    },
    /// Place one contiguous range, in current strip order, in its own workspace
    /// folder or at the root. Use a live capture for a deferred selection gesture.
    SetTabRangeFolder {
        window_id: WindowId,
        tabs: Vec<TabId>,
        folder_id: Option<FolderId>,
    },
    /// Remove a folder with no children or associated tabs. Nothing is moved or closed.
    /// A recently closed tab still counts until it is evicted or its window closes.
    RemoveEmptyFolder {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    /// Reparent a subtree without changing its workspace or moving tabs.
    MoveFolder {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
    },
    /// Reparent a subtree within its workspace, immediately before a live sibling
    /// of the new parent. The source must still have the captured parent.
    /// For append or a move within the same parent, use the existing commands.
    MoveFolderBefore {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        expected_parent: Option<FolderId>,
        parent: Option<FolderId>,
        before: FolderId,
    },
    /// Order a subtree before a sibling, or last if `before` is None.
    /// The current parent must still match, even for an append.
    ReorderFolder {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        before: Option<FolderId>,
    },
    /// Record native window focus, not a request to bring the window forward.
    ReportWindowFocus {
        window_id: WindowId,
        focused: bool,
    },
    /// Set a folder's own expansion state without changing its descendants.
    SetFolderCollapsed {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        collapsed: bool,
    },
    /// Configure, swap or resize a two-tab split; None removes the layout.
    /// This does not activate a tab or request native focus.
    SetSplit {
        window_id: WindowId,
        split: Option<split::Split>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BrowserEvent {
    ProfileCreated {
        id: ProfileId,
        name: String,
    },
    /// For in-memory replay only. Never persist private profile events.
    PrivateProfileCreated {
        id: ProfileId,
        name: String,
    },
    EssentialAdded {
        profile_id: ProfileId,
        id: essentials::EssentialId,
        page: essentials::BuiltinPage,
    },
    EssentialRemoved {
        profile_id: ProfileId,
        id: essentials::EssentialId,
    },
    EmptyWorkspaceRemoved {
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    WorkspaceCreated {
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
    },
    /// For trusted model replay; this event is not a live profile binding.
    CatalogWorkspaceCreated {
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
        issued_anchor: (ProfileStorageId, NonZeroU128),
    },
    WorkspaceRenamed {
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
    },
    WindowOpened {
        id: WindowId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    WindowClosed {
        window_id: WindowId,
    },
    /// The original IDs, not just endpoints: replay cannot pick up new neighbors.
    TabRangeMoved {
        window_id: WindowId,
        tabs: Vec<TabId>,
        before: Option<TabId>,
    },
    /// A strip-order change, independent of activation history.
    TabMoved {
        window_id: WindowId,
        tab_id: TabId,
        before: Option<TabId>,
    },
    WorkspaceMoved {
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        before: Option<WorkspaceId>,
    },
    TabOpened {
        id: TabId,
        window_id: WindowId,
    },
    TabClosed {
        window_id: WindowId,
        tab_id: TabId,
    },
    /// Atomic close of the original IDs in strip order, never new neighbors.
    TabRangeClosed {
        window_id: WindowId,
        tabs: Vec<TabId>,
    },
    TabRestored {
        window_id: WindowId,
        tab_id: TabId,
    },
    TabActivated {
        window_id: WindowId,
        tab_id: TabId,
    },
    FolderRenamed {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        name: String,
    },
    FolderCreated {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        name: String,
    },
    TabFolderSet {
        window_id: WindowId,
        tab_id: TabId,
        folder_id: Option<FolderId>,
    },
    TabRangeFolderSet {
        window_id: WindowId,
        tabs: Vec<TabId>,
        folder_id: Option<FolderId>,
    },
    FolderRemoved {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    FolderMoved {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
    },
    FolderMovedBefore {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        expected_parent: Option<FolderId>,
        parent: Option<FolderId>,
        before: FolderId,
    },
    FolderReordered {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        before: Option<FolderId>,
    },
    /// Repeated reports and late blur notifications are replayable.
    WindowFocusReported {
        window_id: WindowId,
        focused: bool,
    },
    FolderCollapseSet {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        collapsed: bool,
    },
    SplitSet {
        window_id: WindowId,
        split: Option<split::Split>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserError {
    DuplicateProfileId,
    /// The token does not refer to this runtime's live profile opening.
    StaleEssentialAccess,
    EssentialAlreadyPresent,
    EssentialNotFound,
    /// A replayed pin does not have the next unused ID.
    UnexpectedEssentialId,
    EssentialIdExhausted,
    DuplicateWorkspaceId,
    DuplicateWindowId,
    DuplicateTabId,
    /// No larger automatic window ID is representable.
    WindowIdExhausted,
    /// Automatic allocation cannot advance past the highest representable ID.
    TabIdExhausted,
    EmptyName,
    ProfileNotFound,
    /// This operation is limited to regular profiles.
    PrivateProfile,
    WorkspaceNotFound,
    WorkspaceProfileMismatch,
    WorkspaceNotEmpty,
    WorkspaceBindingUnverified,
    WorkspaceStorageMismatch,
    WorkspaceAnchorInUse,
    WorkspaceAnchorRetired,
    WindowNotFound,
    TabNotFound,
    TabNotInWindow,
    TabNotRecentlyClosed,
    InvalidTabRange,
    DuplicateFolderId,
    FolderNotFound,
    FolderNotEmpty,
    FolderWorkspaceMismatch,
    FolderParentMismatch,
    FolderCycle,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BrowserState {
    highest_tab_id: Option<TabId>,
    highest_essential_id: Option<essentials::EssentialId>,
    folders: HashMap<FolderId, folders::Folder>,
    // Keep only IDs so replay or an old snapshot cannot target a replacement folder.
    retired_folders: HashSet<FolderId>,
    folder_order: HashMap<(WorkspaceId, Option<FolderId>), Vec<FolderId>>,
    profiles: HashMap<ProfileId, Profile>,
    workspaces: HashMap<WorkspaceId, Workspace>,
    // A replayed event or old layout must not target a replacement workspace
    // under an ID that was removed in this runtime.
    retired_workspaces: HashSet<WorkspaceId>,
    // Retain only the durable owner/key, never workspace names or content.
    retired_workspace_anchors: HashSet<(ProfileStorageId, NonZeroU128)>,
    windows: HashMap<WindowId, BrowserWindow>,
    // Host callbacks carry only WindowId. Retire closed IDs, but allow
    // previously unseen IDs in any order during session restoration.
    retired_windows: HashSet<WindowId>,
    highest_window_id: Option<WindowId>,
    tabs: HashMap<TabId, Tab>,
    focused_window: Option<WindowId>,
    // Retain only the numeric identity, not any private profile metadata.
    retired_private_profiles: HashSet<ProfileId>,
}

impl BrowserState {
    /// The window reported as focused by the host, independent of tab selection.
    pub fn focused_window(&self) -> Option<WindowId> {
        self.focused_window
    }

    pub fn profile(&self, id: ProfileId) -> Option<&Profile> {
        self.profiles.get(&id)
    }

    pub fn workspace(&self, id: WorkspaceId) -> Option<&Workspace> {
        self.workspaces.get(&id)
    }

    pub fn window(&self, id: WindowId) -> Option<&BrowserWindow> {
        self.windows.get(&id)
    }

    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.tabs.get(&id)
    }

    /// All live profiles, including private ones. Not a list for persistence.
    pub fn profiles(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.values()
    }

    fn remove_empty_workspace(
        &mut self,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    ) -> Result<(), BrowserError> {
        let profile = self
            .profile(profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        if profile.mode() != ProfileMode::Regular {
            return Err(BrowserError::PrivateProfile);
        }
        let workspace = self
            .workspace(workspace_id)
            .ok_or(BrowserError::WorkspaceNotFound)?;
        if workspace.profile_id() != profile_id {
            return Err(BrowserError::WorkspaceProfileMismatch);
        }
        if self
            .windows
            .values()
            .any(|window| window.workspace_id() == workspace_id)
            || self.workspace_folders(workspace_id).next().is_some()
        {
            return Err(BrowserError::WorkspaceNotEmpty);
        }
        let position = profile
            .workspace_ids
            .iter()
            .position(|&id| id == workspace_id)
            .ok_or(BrowserError::WorkspaceProfileMismatch)?;

        let profile = self
            .profiles
            .get_mut(&profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        profile.workspace_ids.remove(position);
        if let Some(anchor) = self
            .workspaces
            .remove(&workspace_id)
            .and_then(|workspace| workspace.issued_anchor)
        {
            self.retired_workspace_anchors.insert(anchor);
        }
        self.retired_workspaces.insert(workspace_id);
        Ok(())
    }

    fn create_profile(
        &mut self,
        id: ProfileId,
        name: String,
        mode: ProfileMode,
    ) -> Result<(), BrowserError> {
        if self.profiles.contains_key(&id) || self.retired_private_profiles.contains(&id) {
            return Err(BrowserError::DuplicateProfileId);
        }
        let name = normalized_name(name)?;
        self.profiles.insert(
            id,
            Profile {
                id,
                mode,
                opening: std::sync::Arc::new(()),
                name,
                workspace_ids: Vec::new(),
                workspace_catalog_owner: None,
                essentials: Vec::new(),
            },
        );
        Ok(())
    }

    pub fn dispatch(&mut self, command: BrowserCommand) -> Result<Vec<BrowserEvent>, BrowserError> {
        let event = match command {
            BrowserCommand::CreateProfile { id, name } => BrowserEvent::ProfileCreated { id, name },
            BrowserCommand::CreatePrivateProfile { id, name } => {
                BrowserEvent::PrivateProfileCreated { id, name }
            }
            BrowserCommand::RemoveEmptyWorkspace {
                profile_id,
                workspace_id,
            } => BrowserEvent::EmptyWorkspaceRemoved {
                profile_id,
                workspace_id,
            },
            BrowserCommand::CreateWorkspace {
                id,
                profile_id,
                name,
            } => BrowserEvent::WorkspaceCreated {
                id,
                profile_id,
                name,
            },
            BrowserCommand::RenameWorkspace {
                id,
                profile_id,
                name,
            } => BrowserEvent::WorkspaceRenamed {
                id,
                profile_id,
                name,
            },
            BrowserCommand::CreateTab { window_id } => {
                let id = self
                    .highest_tab_id
                    .map_or(0, TabId::get)
                    .checked_add(1)
                    .and_then(TabId::new)
                    .ok_or(BrowserError::TabIdExhausted)?;
                BrowserEvent::TabOpened { id, window_id }
            }
            BrowserCommand::CreateWindow {
                profile_id,
                workspace_id,
            } => {
                let id = self
                    .highest_window_id
                    .map_or(0, WindowId::get)
                    .checked_add(1)
                    .and_then(WindowId::new)
                    .ok_or(BrowserError::WindowIdExhausted)?;
                BrowserEvent::WindowOpened {
                    id,
                    profile_id,
                    workspace_id,
                }
            }
            BrowserCommand::OpenWindow {
                id,
                profile_id,
                workspace_id,
            } => BrowserEvent::WindowOpened {
                id,
                profile_id,
                workspace_id,
            },
            BrowserCommand::CloseWindow { window_id } => BrowserEvent::WindowClosed { window_id },
            BrowserCommand::MoveTabRange {
                window_id,
                tabs,
                before,
            } => BrowserEvent::TabRangeMoved {
                window_id,
                tabs,
                before,
            },
            BrowserCommand::MoveTab {
                window_id,
                tab_id,
                before,
            } => BrowserEvent::TabMoved {
                window_id,
                tab_id,
                before,
            },
            BrowserCommand::MoveWorkspace {
                profile_id,
                workspace_id,
                before,
            } => BrowserEvent::WorkspaceMoved {
                profile_id,
                workspace_id,
                before,
            },
            BrowserCommand::OpenTab { id, window_id } => BrowserEvent::TabOpened { id, window_id },
            BrowserCommand::CloseTab { window_id, tab_id } => {
                BrowserEvent::TabClosed { window_id, tab_id }
            }
            BrowserCommand::CloseTabRange { window_id, tabs } => {
                BrowserEvent::TabRangeClosed { window_id, tabs }
            }
            BrowserCommand::RestoreClosedTab { window_id, tab_id } => {
                BrowserEvent::TabRestored { window_id, tab_id }
            }
            BrowserCommand::ActivateTab { window_id, tab_id } => {
                BrowserEvent::TabActivated { window_id, tab_id }
            }
            BrowserCommand::RenameFolder {
                id,
                profile_id,
                workspace_id,
                name,
            } => BrowserEvent::FolderRenamed {
                id,
                profile_id,
                workspace_id,
                name,
            },
            BrowserCommand::CreateFolder {
                id,
                profile_id,
                workspace_id,
                parent,
                name,
            } => BrowserEvent::FolderCreated {
                id,
                profile_id,
                workspace_id,
                parent,
                name,
            },
            BrowserCommand::SetTabFolder {
                window_id,
                tab_id,
                folder_id,
            } => BrowserEvent::TabFolderSet {
                window_id,
                tab_id,
                folder_id,
            },
            BrowserCommand::SetTabRangeFolder {
                window_id,
                tabs,
                folder_id,
            } => BrowserEvent::TabRangeFolderSet {
                window_id,
                tabs,
                folder_id,
            },
            BrowserCommand::RemoveEmptyFolder {
                id,
                profile_id,
                workspace_id,
            } => BrowserEvent::FolderRemoved {
                id,
                profile_id,
                workspace_id,
            },
            BrowserCommand::MoveFolder {
                id,
                profile_id,
                workspace_id,
                parent,
            } => BrowserEvent::FolderMoved {
                id,
                profile_id,
                workspace_id,
                parent,
            },
            BrowserCommand::MoveFolderBefore {
                id,
                profile_id,
                workspace_id,
                expected_parent,
                parent,
                before,
            } => BrowserEvent::FolderMovedBefore {
                id,
                profile_id,
                workspace_id,
                expected_parent,
                parent,
                before,
            },
            BrowserCommand::ReorderFolder {
                id,
                profile_id,
                workspace_id,
                parent,
                before,
            } => BrowserEvent::FolderReordered {
                id,
                profile_id,
                workspace_id,
                parent,
                before,
            },
            BrowserCommand::ReportWindowFocus { window_id, focused } => {
                BrowserEvent::WindowFocusReported { window_id, focused }
            }
            BrowserCommand::SetFolderCollapsed {
                id,
                profile_id,
                workspace_id,
                collapsed,
            } => BrowserEvent::FolderCollapseSet {
                id,
                profile_id,
                workspace_id,
                collapsed,
            },
            BrowserCommand::SetSplit { window_id, split } => {
                BrowserEvent::SplitSet { window_id, split }
            }
        };
        self.reduce(event.clone())?;
        Ok(vec![event])
    }

    pub fn reduce(&mut self, event: BrowserEvent) -> Result<(), BrowserError> {
        match event {
            BrowserEvent::ProfileCreated { id, name } => {
                self.create_profile(id, name, ProfileMode::Regular)?
            }
            BrowserEvent::PrivateProfileCreated { id, name } => {
                self.create_profile(id, name, ProfileMode::Private)?
            }
            BrowserEvent::EssentialAdded {
                profile_id,
                id,
                page,
            } => self.apply_essential_added(profile_id, id, page)?,
            BrowserEvent::EssentialRemoved { profile_id, id } => {
                self.apply_essential_removed(profile_id, id)?;
            }
            BrowserEvent::EmptyWorkspaceRemoved {
                profile_id,
                workspace_id,
            } => self.remove_empty_workspace(profile_id, workspace_id)?,
            BrowserEvent::WorkspaceCreated {
                id,
                profile_id,
                name,
            } => {
                self.apply_workspace_created(id, profile_id, name, None)?;
            }
            BrowserEvent::CatalogWorkspaceCreated {
                id,
                profile_id,
                name,
                issued_anchor,
            } => {
                self.apply_workspace_created(id, profile_id, name, Some(issued_anchor))?;
            }
            BrowserEvent::WorkspaceRenamed {
                id,
                profile_id,
                name,
            } => {
                if !self.profiles.contains_key(&profile_id) {
                    return Err(BrowserError::ProfileNotFound);
                }
                let workspace = self
                    .workspaces
                    .get_mut(&id)
                    .ok_or(BrowserError::WorkspaceNotFound)?;
                if workspace.profile_id != profile_id {
                    return Err(BrowserError::WorkspaceProfileMismatch);
                }
                workspace.name = normalized_name(name)?;
            }
            BrowserEvent::TabRangeMoved {
                window_id,
                tabs,
                before,
            } => self.move_tab_range(window_id, &tabs, before)?,
            BrowserEvent::TabMoved {
                window_id,
                tab_id,
                before,
            } => self.move_tab_range(window_id, &[tab_id], before)?,
            BrowserEvent::WorkspaceMoved {
                profile_id,
                workspace_id,
                before,
            } => {
                let profile = self
                    .profiles
                    .get_mut(&profile_id)
                    .ok_or(BrowserError::ProfileNotFound)?;
                let position = |id| {
                    if !self.workspaces.contains_key(&id) {
                        return Err(BrowserError::WorkspaceNotFound);
                    }
                    profile
                        .workspace_ids
                        .iter()
                        .position(|&candidate| candidate == id)
                        .ok_or(BrowserError::WorkspaceProfileMismatch)
                };
                let from = position(workspace_id)?;
                let to = match before {
                    Some(anchor) => position(anchor)?,
                    None => profile.workspace_ids.len(),
                };
                move_before(&mut profile.workspace_ids, from, to);
            }
            BrowserEvent::WindowOpened {
                id,
                profile_id,
                workspace_id,
            } => {
                if self.windows.contains_key(&id) || self.retired_windows.contains(&id) {
                    return Err(BrowserError::DuplicateWindowId);
                }
                if !self.profiles.contains_key(&profile_id) {
                    return Err(BrowserError::ProfileNotFound);
                }
                let workspace = self
                    .workspaces
                    .get(&workspace_id)
                    .ok_or(BrowserError::WorkspaceNotFound)?;
                if workspace.profile_id != profile_id {
                    return Err(BrowserError::WorkspaceProfileMismatch);
                }
                self.windows.insert(
                    id,
                    BrowserWindow {
                        id,
                        profile_id,
                        workspace_id,
                        tabs: Vec::new(),
                        split: None,
                        mru: vec![],
                        closed: vec![],
                        tab_folders: BTreeMap::new(),
                    },
                );
                // Advance only after successful validation, including replay
                // and explicit out-of-order opens during session restoration.
                self.highest_window_id = self.highest_window_id.max(Some(id));
            }
            BrowserEvent::WindowClosed { window_id } => {
                let window = self
                    .windows
                    .remove(&window_id)
                    .ok_or(BrowserError::WindowNotFound)?;
                self.retired_windows.insert(window_id);
                let profile_id = window.profile_id();
                for id in window.tabs {
                    self.tabs.remove(&id);
                }
                // Do not guess which remaining window, if any, now has focus.
                if self.focused_window == Some(window_id) {
                    self.focused_window = None;
                }
                self.finish_private_profile_after_close(profile_id);
            }
            BrowserEvent::TabOpened { id, window_id } => {
                // A closed tab keeps its ID in its window until restored or
                // evicted from that window's bounded history.
                if self.tabs.contains_key(&id)
                    || self
                        .windows
                        .values()
                        .any(|window| window.id != window_id && window.closed.contains(&id))
                {
                    return Err(BrowserError::DuplicateTabId);
                }
                let window = self
                    .windows
                    .get_mut(&window_id)
                    .ok_or(BrowserError::WindowNotFound)?;
                window.tabs.push(id);
                window.mru.push(id);
                window.closed.retain(|t| *t != id);
                // An explicit new OpenTab is not the same as restoring a closed tab.
                window.tab_folders.remove(&id);
                self.tabs.insert(id, Tab::opened(id, window_id));
                // Advance only after validation, including explicit opens and replay.
                self.highest_tab_id = self.highest_tab_id.max(Some(id));
            }
            BrowserEvent::TabClosed { window_id, tab_id } => {
                self.close_tab_range(window_id, &[tab_id])?
            }
            BrowserEvent::TabRangeClosed { window_id, tabs } => {
                self.close_tab_range(window_id, &tabs)?
            }
            BrowserEvent::TabRestored { window_id, tab_id } => {
                let window = self
                    .windows
                    .get_mut(&window_id)
                    .ok_or(BrowserError::WindowNotFound)?;
                if !window.closed.contains(&tab_id) {
                    return Err(BrowserError::TabNotRecentlyClosed);
                }
                if self.tabs.contains_key(&tab_id) {
                    return Err(BrowserError::DuplicateTabId);
                }
                if let Some(id) = window.tab_folder(tab_id) {
                    let folder = self.folders.get(&id).ok_or(BrowserError::FolderNotFound)?;
                    if folder.workspace_id() != window.workspace_id {
                        return Err(BrowserError::FolderWorkspaceMismatch);
                    }
                }
                window.closed.retain(|closed| *closed != tab_id);
                window.tabs.push(tab_id);
                window.mru.push(tab_id);
                self.tabs.insert(tab_id, Tab::opened(tab_id, window_id));
            }
            BrowserEvent::TabActivated { window_id, tab_id } => {
                let window = self
                    .windows
                    .get_mut(&window_id)
                    .ok_or(BrowserError::WindowNotFound)?;
                let tab = self.tabs.get(&tab_id).ok_or(BrowserError::TabNotFound)?;
                if tab.window_id != window_id {
                    return Err(BrowserError::TabNotInWindow);
                }
                window.mru.retain(|t| *t != tab_id);
                window.mru.push(tab_id);
            }
            BrowserEvent::FolderRenamed {
                id,
                profile_id,
                workspace_id,
                name,
            } => self.rename_folder(id, profile_id, workspace_id, name)?,
            BrowserEvent::FolderCreated {
                id,
                profile_id,
                workspace_id,
                parent,
                name,
            } => self.create_folder(id, profile_id, workspace_id, parent, name)?,
            BrowserEvent::TabFolderSet {
                window_id,
                tab_id,
                folder_id,
            } => self.set_tab_folder(window_id, tab_id, folder_id)?,
            BrowserEvent::TabRangeFolderSet {
                window_id,
                tabs,
                folder_id,
            } => self.set_tab_range_folder(window_id, &tabs, folder_id)?,
            BrowserEvent::FolderRemoved {
                id,
                profile_id,
                workspace_id,
            } => self.remove_empty_folder(id, profile_id, workspace_id)?,
            BrowserEvent::FolderMoved {
                id,
                profile_id,
                workspace_id,
                parent,
            } => self.move_folder(id, profile_id, workspace_id, parent)?,
            BrowserEvent::FolderMovedBefore {
                id,
                profile_id,
                workspace_id,
                expected_parent,
                parent,
                before,
            } => self.move_folder_before(
                id,
                profile_id,
                workspace_id,
                expected_parent,
                parent,
                before,
            )?,
            BrowserEvent::FolderReordered {
                id,
                profile_id,
                workspace_id,
                parent,
                before,
            } => self.reorder_folder(id, profile_id, workspace_id, parent, before)?,
            BrowserEvent::WindowFocusReported { window_id, focused } => {
                if !self.windows.contains_key(&window_id) {
                    return Err(BrowserError::WindowNotFound);
                }
                if focused {
                    self.focused_window = Some(window_id);
                } else if self.focused_window == Some(window_id) {
                    // Another window may have gained focus before this blur arrived.
                    self.focused_window = None;
                }
            }
            BrowserEvent::FolderCollapseSet {
                id,
                profile_id,
                workspace_id,
                collapsed,
            } => self.set_folder_collapsed(id, profile_id, workspace_id, collapsed)?,
            BrowserEvent::SplitSet { window_id, split } => {
                let window = self
                    .windows
                    .get_mut(&window_id)
                    .ok_or(BrowserError::WindowNotFound)?;
                if let Some(pair) = split {
                    for id in pair.tabs() {
                        let tab = self.tabs.get(&id).ok_or(BrowserError::TabNotFound)?;
                        if tab.window_id != window_id {
                            return Err(BrowserError::TabNotInWindow);
                        }
                    }
                }
                window.split = split;
            }
        }
        Ok(())
    }

    fn close_tab_range(&mut self, window_id: WindowId, tabs: &[TabId]) -> Result<(), BrowserError> {
        let window = self
            .windows
            .get_mut(&window_id)
            .ok_or(BrowserError::WindowNotFound)?;
        let first = *tabs.first().ok_or(BrowserError::InvalidTabRange)?;
        for id in tabs {
            let tab = self.tabs.get(id).ok_or(BrowserError::TabNotFound)?;
            if tab.window_id != window_id {
                return Err(BrowserError::TabNotInWindow);
            }
        }
        let start = window
            .tabs
            .iter()
            .position(|&id| id == first)
            .ok_or(BrowserError::InvalidTabRange)?;
        if !window.tabs[start..].starts_with(tabs) {
            return Err(BrowserError::InvalidTabRange);
        }

        // All validation precedes any change, including focus and history.
        let closing: HashSet<_> = tabs.iter().copied().collect();
        if let Some(pair) = window.split {
            let [first, second] = pair.tabs();
            match (closing.contains(&first), closing.contains(&second)) {
                (true, true) => window.split = None,
                (true, false) => window.collapse_split_on_close(first),
                (false, true) => window.collapse_split_on_close(second),
                (false, false) => {}
            }
        }
        for id in tabs {
            self.tabs.remove(id);
        }
        window.tabs.drain(start..start + tabs.len());
        window.mru.retain(|id| !closing.contains(id));
        window
            .closed
            .splice(..0, tabs.iter().rev().copied().take(RECENTLY_CLOSED_LIMIT));
        // Forget placement for older closed tabs, including members of a large
        // newly closed range that never fit in the bounded history.
        if !window.tab_folders.is_empty() {
            for id in tabs.iter().rev().skip(RECENTLY_CLOSED_LIMIT) {
                window.tab_folders.remove(id);
            }
            for id in window.closed.iter().skip(RECENTLY_CLOSED_LIMIT) {
                window.tab_folders.remove(id);
            }
        }
        window.closed.truncate(RECENTLY_CLOSED_LIMIT);
        Ok(())
    }

    fn move_tab_range(
        &mut self,
        window_id: WindowId,
        tabs: &[TabId],
        before: Option<TabId>,
    ) -> Result<(), BrowserError> {
        let window = self
            .windows
            .get_mut(&window_id)
            .ok_or(BrowserError::WindowNotFound)?;
        let position = |id| {
            if !self.tabs.contains_key(&id) {
                return Err(BrowserError::TabNotFound);
            }
            window
                .tabs
                .iter()
                .position(|&candidate| candidate == id)
                .ok_or(BrowserError::TabNotInWindow)
        };
        let first = *tabs.first().ok_or(BrowserError::InvalidTabRange)?;
        let start = position(first)?;
        if !window.tabs[start..].starts_with(tabs) {
            return Err(BrowserError::InvalidTabRange);
        }
        let end = start + tabs.len();
        let to = before
            .map(position)
            .transpose()?
            .unwrap_or(window.tabs.len());

        // Rotate only the affected strip segment. An internal anchor, or the
        // tab immediately following the selection, already needs no movement.
        if to < start {
            window.tabs[to..end].rotate_right(tabs.len());
        } else if to > end {
            window.tabs[start..to].rotate_left(tabs.len());
        }
        Ok(())
    }
}

// Both positions are resolved before mutation. Moving forward excludes
// the anchor (which may be order.len()); moving backward shifts it right.
fn move_before<T>(order: &mut [T], from: usize, to: usize) {
    if from < to {
        order[from..to].rotate_left(1);
    } else if from > to {
        order[to..=from].rotate_right(1);
    }
}

fn normalized_name(name: String) -> Result<String, BrowserError> {
    let name = name.trim();
    if name.is_empty() {
        Err(BrowserError::EmptyName)
    } else {
        Ok(name.to_owned())
    }
}
pub mod bookmark_folders;
mod bookmark_search;
pub mod essentials;
pub mod folders;
pub mod history;
pub mod presentation;
mod private_lifecycle;
pub mod profile_storage_id;
pub mod registry;
pub mod session;
pub mod split;
pub mod tab_cycle;
pub mod tab_search;
pub mod tab_selection;
mod workspace_identity;
