use std::sync::Arc;

use super::{BrowserCommand, BrowserError, BrowserEvent, BrowserState, FolderId, TabId, WindowId};

/// A transient range in one window, tied to the selected live tab openings.
/// This is not a replay event or a persistent selection.
pub struct TabRangeSelection {
    window_id: WindowId,
    tabs: Vec<SelectedTab>,
}

struct SelectedTab {
    id: TabId,
    opening: Arc<()>,
}

impl BrowserState {
    /// Capture the inclusive range in strip order, without changing focus or
    /// storing a selection in the model. Both endpoints must belong to this window.
    pub fn capture_tab_range(
        &self,
        window_id: WindowId,
        anchor: TabId,
        target: TabId,
    ) -> Option<TabRangeSelection> {
        let range = self.window(window_id)?.tab_range(anchor, target)?;
        let tabs = range
            .iter()
            .map(|&id| {
                let tab = self.tab(id).filter(|tab| tab.window_id() == window_id)?;
                Some(SelectedTab {
                    id,
                    opening: Arc::clone(&tab.opening),
                })
            })
            .collect::<Option<_>>()?;
        Some(TabRangeSelection { window_id, tabs })
    }
}

impl TabRangeSelection {
    /// Move these same openings within the captured window, as one model operation.
    /// The current range must still be contiguous and in the captured order.
    /// An intact range can shift; a reopened tab or independently replayed state
    /// cannot reuse this capture. `before` is resolved in the live strip at drop time.
    /// The existing replayable move event is unchanged.
    pub fn move_before(
        &self,
        state: &mut BrowserState,
        window_id: WindowId,
        before: Option<TabId>,
    ) -> Result<Vec<BrowserEvent>, BrowserError> {
        let tabs = self.validate_openings(state, window_id)?;
        // Dispatch validates the live order and destination before mutating.
        state.dispatch(BrowserCommand::MoveTabRange {
            window_id,
            tabs,
            before,
        })
    }

    /// Set the folder of this same live range in one operation. The current
    /// range must still be contiguous and in captured order. A folder must
    /// belong to this window's workspace; None explicitly selects its root.
    /// Placement changes do not affect strip order, active tab, or split.
    pub fn set_folder(
        &self,
        state: &mut BrowserState,
        window_id: WindowId,
        folder_id: Option<FolderId>,
    ) -> Result<Vec<BrowserEvent>, BrowserError> {
        let tabs = self.validate_openings(state, window_id)?;
        state.dispatch(BrowserCommand::SetTabRangeFolder {
            window_id,
            tabs,
            folder_id,
        })
    }

    fn validate_openings(
        &self,
        state: &BrowserState,
        window_id: WindowId,
    ) -> Result<Vec<TabId>, BrowserError> {
        if self.window_id != window_id
            || self.tabs.iter().any(|saved| {
                !state.tab(saved.id).is_some_and(|live| {
                    live.window_id() == window_id && Arc::ptr_eq(&saved.opening, &live.opening)
                })
            })
        {
            return Err(BrowserError::InvalidTabRange);
        }
        Ok(self.tabs.iter().map(|tab| tab.id).collect())
    }
}
