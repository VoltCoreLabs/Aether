//! Model-only visibility of sidebar tab rows, independent of visible WebViews.
use std::collections::{HashMap, hash_map::Entry};

use super::{BrowserError, BrowserState, TabId, WindowId};

impl BrowserState {
    /// Select open tab rows of this window in unchanged strip order.
    /// A tab inside a collapsed folder or its descendant is hidden; a root tab
    /// is always included. This does not hide the folder header or change
    /// activation, split panes, engine bindings, or recently closed state.
    pub fn visible_sidebar_tabs(&self, window_id: WindowId) -> Result<Vec<TabId>, BrowserError> {
        let window = self.window(window_id).ok_or(BrowserError::WindowNotFound)?;
        let profile = window.profile_id();
        let workspace = window.workspace_id();
        let mut expanded_paths = HashMap::new();
        let mut rows = Vec::new();
        for &tab in window.tabs() {
            let Some(folder_id) = window.tab_folder(tab) else {
                rows.push(tab);
                continue;
            };
            let show = match expanded_paths.entry(folder_id) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    let folder = self.folder_in(folder_id, workspace)?;
                    // Folder visibility itself excludes only collapsed ancestors:
                    // a folder header stays available when its own contents fold.
                    let visible = !folder.is_collapsed()
                        && self.is_folder_visible(profile, workspace, folder_id)?;
                    *entry.insert(visible)
                }
            };
            if show {
                rows.push(tab);
            }
        }
        Ok(rows)
    }
}
