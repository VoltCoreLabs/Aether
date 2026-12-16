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

#[test]
fn lazy_candidates_follow_the_snapshot_only_while_active_and_unbound() {
    use browser_domain::registry::{Registry, ViewId};

    let mut state = BrowserState::default();
    let owner = profile(&mut state, 1);
    let first = window(&mut state, owner, 1);
    let second = window(&mut state, owner, 2);
    let [a, b, c] = [1, 2, 3].map(|n| TabId::new(n).unwrap());
    for (id, window_id) in [(a, first), (b, first), (c, second)] {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    let snapshot = state.profile_layout(owner).unwrap();
    let mut registry = Registry::default();
    assert!(
        snapshot
            .lazy_candidates(&state, &registry)
            .eq([(first, b), (second, c)])
    );

    let shown = registry
        .bind(&state, first, b, ViewId::new(1).unwrap())
        .unwrap();
    assert!(
        snapshot
            .lazy_candidates(&state, &registry)
            .eq([(second, c)])
    );
    assert!(registry.detach(shown));
    state
        .dispatch(ActivateTab {
            window_id: first,
            tab_id: a,
        })
        .unwrap();
    assert!(
        snapshot
            .lazy_candidates(&state, &registry)
            .eq([(second, c)])
    );
    state
        .dispatch(CloseTab {
            window_id: second,
            tab_id: c,
        })
        .unwrap();
    assert_eq!(snapshot.lazy_candidates(&state, &registry).next(), None);
    assert!(snapshot.active_tabs().eq([(first, b), (second, c)]));
}

#[test]
fn matching_window_and_tab_ids_do_not_authorize_another_profile_or_workspace() {
    use browser_domain::registry::Registry;

    let mut source = BrowserState::default();
    let owner = profile(&mut source, 1);
    let window_id = window(&mut source, owner, 1);
    let id = TabId::new(7).unwrap();
    source.dispatch(OpenTab { id, window_id }).unwrap();
    let snapshot = source.profile_layout(owner).unwrap();
    let registry = Registry::default();
    assert_eq!(
        snapshot
            .lazy_candidates(&BrowserState::default(), &registry)
            .next(),
        None
    );

    for (profile_no, workspace_no) in [(2, 101), (1, 102)] {
        let mut live = BrowserState::default();
        let profile_id = profile(&mut live, profile_no);
        let workspace_id = WorkspaceId::new(workspace_no).unwrap();
        live.dispatch(CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Other".into(),
        })
        .unwrap();
        live.dispatch(OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        })
        .unwrap();
        live.dispatch(OpenTab { id, window_id }).unwrap();
        assert_eq!(snapshot.lazy_candidates(&live, &registry).next(), None);
    }
}
