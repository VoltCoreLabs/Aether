#![doc = include_str!("../README.md")]

pub mod profile_catalog;
use std::{collections::HashMap, num::NonZeroU64};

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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    id: ProfileId,
    name: String,
}

impl Profile {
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
    mru: Vec<TabId>,
    closed: Vec<TabId>,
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
}

impl Tab {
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
    CreateWorkspace {
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
    },
    /// Open with an ID greater than any previously opened in this state.
    /// The allocated ID is returned in [`BrowserEvent::TabOpened`].
    CreateTab {
        window_id: WindowId,
    },
    OpenWindow {
        id: WindowId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    /// Move a tab before another in its window, or to the end with `None`.
    /// Moving a tab before itself leaves the order unchanged.
    MoveTab {
        window_id: WindowId,
        tab_id: TabId,
        before: Option<TabId>,
    },
    OpenTab {
        id: TabId,
        window_id: WindowId,
    },
    CloseTab {
        window_id: WindowId,
        tab_id: TabId,
    },
    RestoreClosedTab {
        window_id: WindowId,
        tab_id: TabId,
    },
    ActivateTab {
        window_id: WindowId,
        tab_id: TabId,
    },
    /// Create a folder in an existing workspace. None denotes a root folder.
    CreateFolder {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        name: String,
    },
    /// Reparent a subtree without changing its workspace or moving tabs.
    MoveFolder {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
    },
    /// Record native window focus, not a request to bring the window forward.
    ReportWindowFocus {
        window_id: WindowId,
        focused: bool,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BrowserEvent {
    ProfileCreated {
        id: ProfileId,
        name: String,
    },
    WorkspaceCreated {
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
    },
    WindowOpened {
        id: WindowId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
    },
    /// A strip-order change, independent of activation history.
    TabMoved {
        window_id: WindowId,
        tab_id: TabId,
        before: Option<TabId>,
    },
    TabOpened {
        id: TabId,
        window_id: WindowId,
    },
    TabClosed {
        window_id: WindowId,
        tab_id: TabId,
    },
    TabRestored {
        window_id: WindowId,
        tab_id: TabId,
    },
    TabActivated {
        window_id: WindowId,
        tab_id: TabId,
    },
    FolderCreated {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
        name: String,
    },
    FolderMoved {
        id: FolderId,
        profile_id: ProfileId,
        workspace_id: WorkspaceId,
        parent: Option<FolderId>,
    },
    /// Repeated reports and late blur notifications are replayable.
    WindowFocusReported {
        window_id: WindowId,
        focused: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserError {
    DuplicateProfileId,
    DuplicateWorkspaceId,
    DuplicateWindowId,
    DuplicateTabId,
    /// Automatic allocation cannot advance past the highest representable ID.
    TabIdExhausted,
    EmptyName,
    ProfileNotFound,
    WorkspaceNotFound,
    WorkspaceProfileMismatch,
    WindowNotFound,
    TabNotFound,
    TabNotInWindow,
    TabNotRecentlyClosed,
    DuplicateFolderId,
    FolderNotFound,
    FolderWorkspaceMismatch,
    FolderCycle,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BrowserState {
    highest_tab_id: Option<TabId>,
    folders: HashMap<FolderId, folders::Folder>,
    profiles: HashMap<ProfileId, Profile>,
    workspaces: HashMap<WorkspaceId, Workspace>,
    windows: HashMap<WindowId, BrowserWindow>,
    tabs: HashMap<TabId, Tab>,
    focused_window: Option<WindowId>,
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

    pub fn profiles(&self) -> impl Iterator<Item = &Profile> {
        self.profiles.values()
    }

    pub fn dispatch(&mut self, command: BrowserCommand) -> Result<Vec<BrowserEvent>, BrowserError> {
        let event = match command {
            BrowserCommand::CreateProfile { id, name } => BrowserEvent::ProfileCreated { id, name },
            BrowserCommand::CreateWorkspace {
                id,
                profile_id,
                name,
            } => BrowserEvent::WorkspaceCreated {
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
            BrowserCommand::OpenWindow {
                id,
                profile_id,
                workspace_id,
            } => BrowserEvent::WindowOpened {
                id,
                profile_id,
                workspace_id,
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
            BrowserCommand::OpenTab { id, window_id } => BrowserEvent::TabOpened { id, window_id },
            BrowserCommand::CloseTab { window_id, tab_id } => {
                BrowserEvent::TabClosed { window_id, tab_id }
            }
            BrowserCommand::RestoreClosedTab { window_id, tab_id } => {
                BrowserEvent::TabRestored { window_id, tab_id }
            }
            BrowserCommand::ActivateTab { window_id, tab_id } => {
                BrowserEvent::TabActivated { window_id, tab_id }
            }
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
            BrowserCommand::ReportWindowFocus { window_id, focused } => {
                BrowserEvent::WindowFocusReported { window_id, focused }
            }
        };
        self.reduce(event.clone())?;
        Ok(vec![event])
    }

    pub fn reduce(&mut self, event: BrowserEvent) -> Result<(), BrowserError> {
        match event {
            BrowserEvent::ProfileCreated { id, name } => {
                if self.profiles.contains_key(&id) {
                    return Err(BrowserError::DuplicateProfileId);
                }
                let name = normalized_name(name)?;
                self.profiles.insert(id, Profile { id, name });
            }
            BrowserEvent::WorkspaceCreated {
                id,
                profile_id,
                name,
            } => {
                if self.workspaces.contains_key(&id) {
                    return Err(BrowserError::DuplicateWorkspaceId);
                }
                if !self.profiles.contains_key(&profile_id) {
                    return Err(BrowserError::ProfileNotFound);
                }
                let name = normalized_name(name)?;
                self.workspaces.insert(
                    id,
                    Workspace {
                        id,
                        profile_id,
                        name,
                    },
                );
            }
            BrowserEvent::TabMoved {
                window_id,
                tab_id,
                before,
            } => {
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
                let from = position(tab_id)?;
                let to = match before {
                    Some(anchor) => position(anchor)?,
                    None => window.tabs.len(),
                };

                // Resolve both IDs first. Moving forward excludes the anchor;
                // moving backward shifts it right to make room for the tab.
                if from < to {
                    window.tabs[from..to].rotate_left(1);
                } else if from > to {
                    window.tabs[to..=from].rotate_right(1);
                }
            }
            BrowserEvent::WindowOpened {
                id,
                profile_id,
                workspace_id,
            } => {
                if self.windows.contains_key(&id) {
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
                        mru: vec![],
                        closed: vec![],
                    },
                );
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
                self.tabs.insert(id, Tab { id, window_id });
                // Advance only after validation, including explicit opens and replay.
                self.highest_tab_id = self.highest_tab_id.max(Some(id));
            }
            BrowserEvent::TabClosed { window_id, tab_id } => {
                let window = self
                    .windows
                    .get_mut(&window_id)
                    .ok_or(BrowserError::WindowNotFound)?;
                let tab = self.tabs.get(&tab_id).ok_or(BrowserError::TabNotFound)?;
                if tab.window_id != window_id {
                    return Err(BrowserError::TabNotInWindow);
                }
                self.tabs.remove(&tab_id);
                window.tabs.retain(|t| *t != tab_id);
                window.mru.retain(|t| *t != tab_id);
                window.closed.insert(0, tab_id);
                window.closed.truncate(20);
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
                window.closed.retain(|closed| *closed != tab_id);
                window.tabs.push(tab_id);
                window.mru.push(tab_id);
                self.tabs.insert(
                    tab_id,
                    Tab {
                        id: tab_id,
                        window_id,
                    },
                );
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
            BrowserEvent::FolderCreated {
                id,
                profile_id,
                workspace_id,
                parent,
                name,
            } => self.create_folder(id, profile_id, workspace_id, parent, name)?,
            BrowserEvent::FolderMoved {
                id,
                profile_id,
                workspace_id,
                parent,
            } => self.move_folder(id, profile_id, workspace_id, parent)?,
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
        }
        Ok(())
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
pub mod folders;
pub mod presentation;
pub mod profile_storage_id;
pub mod registry;
pub mod session;
