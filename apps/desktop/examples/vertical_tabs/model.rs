use aether::sidebar::{
    DEFAULT_WIDTH, MAX_WIDTH, MIN_PAGE_WIDTH, MIN_WIDTH, STANDARD_ROW_HEIGHT, WIDTH_STEP,
};
use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    presentation::{Activation, FrameStamp, Presentation},
    registry::{Registry, ViewId},
};

pub(super) struct Sidebar {
    expanded: u16,
    pub collapsed: bool,
    pub height: u16,
    pub gap: u16,
}

impl Sidebar {
    // The local Servo document is 320 px wide with 8 px of padding on each side.
    pub const CONTENT_WIDTH: u16 = MIN_PAGE_WIDTH + 16;
    pub const STEP: u16 = WIDTH_STEP;
    pub const MIN: u16 = MIN_WIDTH;
    const MAX: u16 = MAX_WIDTH;

    pub fn new(width: Option<u16>, density: Option<&str>) -> Self {
        let (height, gap) = match density {
            Some("compact") => (32, 2),
            Some("airy") => (44, 6),
            _ => (STANDARD_ROW_HEIGHT, 4),
        };
        Self {
            expanded: width.unwrap_or(DEFAULT_WIDTH).clamp(Self::MIN, Self::MAX),
            collapsed: false,
            height,
            gap,
        }
    }

    pub fn width(&self) -> u16 {
        if self.collapsed { 56 } else { self.expanded }
    }

    pub fn limit(window_width: f32) -> u16 {
        (window_width as u16)
            .saturating_sub(Self::CONTENT_WIDTH)
            .clamp(Self::MIN, Self::MAX)
    }

    pub fn visible_width(&self, window_width: f32) -> u16 {
        self.width().min(Self::limit(window_width))
    }

    pub fn resize(&mut self, width: f32, window_width: f32) {
        if !self.collapsed {
            self.expanded = (width.round() as u16).clamp(Self::MIN, Self::limit(window_width));
        }
    }
}

/// A fixed pair: the domain owns order and selection, not the widget tree.
pub(super) struct Tabs {
    state: BrowserState,
    window: WindowId,
    registry: Registry,
    presentation: Presentation,
}

impl Tabs {
    pub fn new() -> Self {
        let profile_id = ProfileId::new(1).unwrap();
        let workspace_id = WorkspaceId::new(1).unwrap();
        let window = WindowId::new(1).unwrap();
        let mut state = BrowserState::default();
        for command in [
            BrowserCommand::CreateProfile {
                id: profile_id,
                name: "Local".into(),
            },
            BrowserCommand::CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Pair".into(),
            },
            BrowserCommand::OpenWindow {
                id: window,
                profile_id,
                workspace_id,
            },
        ] {
            state.dispatch(command).unwrap();
        }
        let mut registry = Registry::default();
        for n in 1..=2 {
            let id = TabId::new(n).unwrap();
            state
                .dispatch(BrowserCommand::OpenTab {
                    id,
                    window_id: window,
                })
                .unwrap();
            registry
                .bind(&state, window, id, ViewId::new(n).unwrap())
                .unwrap();
        }
        Self {
            state,
            window,
            registry,
            presentation: Presentation::default(),
        }
    }

    pub fn order(&self) -> [TabId; 2] {
        self.state
            .window(self.window)
            .unwrap()
            .tabs()
            .try_into()
            .unwrap()
    }

    pub fn selected(&self) -> TabId {
        self.state
            .window(self.window)
            .unwrap()
            .active_tab()
            .unwrap()
    }

    pub fn activate(&mut self, tab_id: TabId) -> Activation {
        self.state
            .dispatch(BrowserCommand::ActivateTab {
                window_id: self.window,
                tab_id,
            })
            .unwrap();
        self.presentation
            .activate(&self.registry, self.registry.for_tab(tab_id).unwrap())
            .unwrap()
    }

    pub fn accept(&mut self, stamp: &FrameStamp) -> bool {
        self.presentation.accept(&self.registry, stamp)
    }
}
