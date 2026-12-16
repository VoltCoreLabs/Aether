use browser_domain::{
    BrowserCommand::{ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow},
    BrowserError, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
};

fn profile(state: &mut BrowserState, key: u64) -> ProfileId {
    let id = ProfileId::new(key).unwrap();
    state
        .dispatch(CreateProfile {
            id,
            name: format!("Profile {key}"),
        })
        .unwrap();
    id
}

fn window(state: &mut BrowserState, profile_id: ProfileId, key: u64) -> WindowId {
    let id = WindowId::new(key).unwrap();
    let workspace_id = WorkspaceId::new(100 + key).unwrap();
    state
        .dispatch(CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Work".into(),
        })
        .unwrap();
    state
        .dispatch(OpenWindow {
            id,
            profile_id,
            workspace_id,
        })
        .unwrap();
    id
}

#[test]
fn distinguishes_an_empty_profile_from_an_unknown_one() {
    let mut state = BrowserState::default();
    let id = profile(&mut state, 1);
    let empty = state.profile_layout(id).unwrap();
    assert_eq!(empty.profile_id(), id);
    assert!(empty.windows().is_empty());
    assert_eq!(empty.active_tabs().next(), None);
    assert_eq!(
        state.profile_layout(ProfileId::new(2).unwrap()),
        Err(BrowserError::ProfileNotFound)
    );
}

#[test]
fn layout_is_sorted_profile_local_and_owned_across_model_changes() {
    let mut state = BrowserState::default();
    let owner = profile(&mut state, 1);
    let other = profile(&mut state, 2);
    let last = window(&mut state, owner, 9);
    let foreign = window(&mut state, other, 1);
    let empty = window(&mut state, owner, 7);
    let first = window(&mut state, owner, 2);
    let [a, b, c] = [1, 2, 3].map(|id| TabId::new(id).unwrap());
    for (id, window_id) in [(a, last), (b, foreign), (c, first)] {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    let layout = state.profile_layout(owner).unwrap();
    state
        .dispatch(CloseTab {
            window_id: last,
            tab_id: a,
        })
        .unwrap();

    let windows = layout.windows();
    assert_eq!(
        windows.iter().map(|w| w.id).collect::<Vec<_>>(),
        [first, empty, last]
    );
    assert_eq!(windows[0].workspace_id, WorkspaceId::new(102).unwrap());
    assert!(windows[1].tabs.is_empty());
    assert_eq!(windows[1].active_tab, None);
    assert_eq!(windows[2].tabs, [a]);
    assert_eq!(
        layout.active_tabs().collect::<Vec<_>>(),
        [(first, c), (last, a)]
    );
    let updated = state.profile_layout(owner).unwrap();
    assert_eq!(updated.windows()[2].id, last);
    assert!(updated.windows()[2].tabs.is_empty());
    assert!(updated.active_tabs().eq([(first, c)]));
    let separate = state.profile_layout(other).unwrap();
    assert_eq!(separate.windows().len(), 1);
    assert!(separate.active_tabs().eq([(foreign, b)]));
}

#[test]
fn a_hundred_open_tabs_keep_strip_order_but_only_one_is_active() {
    let mut state = BrowserState::default();
    let owner = profile(&mut state, 1);
    let window_id = window(&mut state, owner, 1);
    let tabs: Vec<_> = (1..=100).rev().map(|n| TabId::new(n).unwrap()).collect();
    for &id in &tabs {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    let tab_id = tabs[23];
    state.dispatch(ActivateTab { window_id, tab_id }).unwrap();

    let layout = state.profile_layout(owner).unwrap();
    assert_eq!(layout.windows()[0].tabs, tabs);
    assert_eq!(layout.windows()[0].active_tab, Some(tab_id));
    assert!(layout.active_tabs().eq([(window_id, tab_id)]));
}
