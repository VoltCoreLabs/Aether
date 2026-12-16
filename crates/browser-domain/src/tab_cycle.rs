//! Transient, window-local MRU preview. No engine handles or persistent state.

use crate::{BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId};

/// One keyboard gesture. Drop on cancellation or loss of focus.
/// Only dispatch the command from [`Self::finish`] when the gesture ends.
pub struct TabCycle {
    window_id: WindowId,
    profile_id: ProfileId,
    workspace_id: WorkspaceId,
    order: Vec<TabId>,
    index: usize,
}

impl TabCycle {
    /// Start on the active tab. The first step previews a different one.
    pub fn start(state: &BrowserState) -> Option<Self> {
        let window = state.window(state.focused_window()?)?;
        if window.tabs().len() < 2 {
            return None;
        }
        Some(Self {
            window_id: window.id(),
            profile_id: window.profile_id(),
            workspace_id: window.workspace_id(),
            order: window.tabs_by_recency().collect(),
            index: 0,
        })
    }

    /// Preview the next less recently used tab, wrapping at the end.
    pub fn forward(&mut self) -> TabId {
        self.index = (self.index + 1) % self.order.len();
        self.order[self.index]
    }

    /// Preview the preceding tab, wrapping to the least recent at the start.
    pub fn backward(&mut self) -> TabId {
        self.index = self.index.checked_sub(1).unwrap_or(self.order.len() - 1);
        self.order[self.index]
    }

    /// Return a command for immediate dispatch only if the preview still
    /// matches the focused window and its MRU order. A full lap is a no-op.
    pub fn finish(self, state: &BrowserState) -> Option<BrowserCommand> {
        let window = state.window(state.focused_window()?)?;
        if self.index == 0
            || window.id() != self.window_id
            || window.profile_id() != self.profile_id
            || window.workspace_id() != self.workspace_id
            || !window.tabs_by_recency().eq(self.order.iter().copied())
        {
            return None;
        }
        Some(BrowserCommand::ActivateTab {
            window_id: self.window_id,
            tab_id: self.order[self.index],
        })
    }
}
