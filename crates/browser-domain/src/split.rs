//! One optional two-tab layout per window, without native views or geometry.
use super::{BrowserCommand, BrowserState, BrowserWindow, TabId, WindowId};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Axis {
    /// The first tab is on the left.
    Horizontal,
    /// The first tab is on top.
    Vertical,
}

/// An ordered pair of distinct tabs and the first pane's share of the space.
/// Window ownership is validated when the layout is applied to the model.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Split {
    tabs: [TabId; 2],
    axis: Axis,
    first_percent: u8,
}

impl Split {
    pub fn new(tabs: [TabId; 2], axis: Axis, first_percent: u8) -> Option<Self> {
        (tabs[0] != tabs[1] && (1..100).contains(&first_percent)).then_some(Self {
            tabs,
            axis,
            first_percent,
        })
    }

    pub fn tabs(self) -> [TabId; 2] {
        self.tabs
    }

    pub fn axis(self) -> Axis {
        self.axis
    }

    pub fn first_percent(self) -> u8 {
        self.first_percent
    }

    pub fn resized(self, first_percent: u8) -> Option<Self> {
        Self::new(self.tabs, self.axis, first_percent)
    }

    /// Exchange the two tabs, keeping the divider position unchanged.
    #[must_use]
    pub fn swapped(mut self) -> Self {
        self.tabs.swap(0, 1);
        self
    }
}

/// Read-only snapshot of the active content in a non-empty window.
/// Recompute after window state changes. This says nothing about native
/// focus, occlusion or whether a particular view is ready to paint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VisibleLayout {
    focused: TabId,
    split: Option<Split>,
}

impl VisibleLayout {
    /// One tab or both panes in display order, never in MRU order.
    pub fn tabs(&self) -> &[TabId] {
        match &self.split {
            Some(pair) => &pair.tabs,
            None => std::slice::from_ref(&self.focused),
        }
    }

    /// The window-local command target. Exactly one visible tab has focus.
    pub fn focused_tab(self) -> TabId {
        self.focused
    }

    /// Geometry settings only for a pair that is currently visible.
    pub fn split(self) -> Option<Split> {
        self.split
    }
    /// Select a zero-based pane for immediate dispatch in the focused window.
    /// This snapshot must come from the same model and still match the whole
    /// current layout. The selected pane itself may already be active.
    ///
    /// Equality here is not a generation check: changing away and back to
    /// the identical layout does not invalidate this value. Do not queue the
    /// returned command across model or window focus changes.
    pub fn activation_command(
        self,
        state: &BrowserState,
        window_id: WindowId,
        pane: usize,
    ) -> Option<BrowserCommand> {
        if state.focused_window() != Some(window_id)
            || state.window(window_id)?.visible_layout()? != self
        {
            return None;
        }
        let &tab_id = self.tabs().get(pane)?;
        (tab_id != self.focused_tab()).then_some(BrowserCommand::ActivateTab { window_id, tab_id })
    }
}

impl BrowserWindow {
    /// Project the current selection without activating or binding any tabs.
    /// A third tab is shown alone, leaving the configured [pair](Self::split)
    /// intact. A window with no active tab has no visible layout.
    pub fn visible_layout(&self) -> Option<VisibleLayout> {
        let focused = self.active_tab()?;
        let split = self.split.filter(|pair| pair.tabs.contains(&focused));
        Some(VisibleLayout { focused, split })
    }

    /// Configured layout, retained when a different tab is active. The active
    /// tab identifies the focused pane only when it belongs to the pair.
    pub fn split(&self) -> Option<Split> {
        self.split
    }

    pub(super) fn collapse_split_on_close(&mut self, closing: TabId) {
        let Some(pair) = self.split else { return };
        let [first, second] = pair.tabs();
        let survivor = if closing == first {
            second
        } else if closing == second {
            first
        } else {
            return;
        };
        self.split = None;
        // Only a focused pane hands focus to its sibling. Closing a hidden
        // pane must leave the active tab and ordinary MRU fallback alone.
        if self.active_tab() == Some(closing) {
            self.mru.retain(|&id| id != survivor);
            self.mru.push(survivor);
        }
    }
}
