//! One optional two-tab layout per window, without native views or geometry.
use super::{BrowserWindow, TabId};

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

impl BrowserWindow {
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
