use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        ReportWindowFocus, SetSplit,
    },
    BrowserError::DuplicateTabId,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::Registry,
    session::RestoreLayoutError,
    split::{Axis, Split},
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn registered() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: profile(n),
                name: "Profile".into(),
            })
            .unwrap();
        state
            .dispatch(CreateWorkspace {
                id: WorkspaceId::new(n).unwrap(),
                profile_id: profile(n),
                name: "Space".into(),
            })
            .unwrap();
    }
    state
}

fn add(state: &mut BrowserState, owner: u64, n: u64, tabs: [u64; 3], pair: Split) {
    let window_id = window(n);
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id: profile(owner),
            workspace_id: WorkspaceId::new(owner).unwrap(),
        })
        .unwrap();
    for id in tabs.map(tab) {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    state
        .dispatch(SetSplit {
            window_id,
            split: Some(pair),
        })
        .unwrap();
}

fn source() -> BrowserState {
    let mut state = registered();
    let horizontal = Split::new([tab(41), tab(43)], Axis::Horizontal, 50)
        .unwrap()
        .resized(68)
        .unwrap()
        .swapped();
    add(&mut state, 1, 4, [41, 42, 43], horizontal);
    state
        .dispatch(ActivateTab {
            window_id: window(4),
            tab_id: tab(41),
        })
        .unwrap();
    // Window 2 has a configured pair while a third tab is active.
    add(
        &mut state,
        1,
        2,
        [21, 22, 23],
        Split::new([tab(22), tab(21)], Axis::Vertical, 35).unwrap(),
    );
    add(
        &mut state,
        2,
        8,
        [81, 82, 83],
        Split::new([tab(81), tab(83)], Axis::Vertical, 40).unwrap(),
    );
    state
}

#[test]
fn the_full_snapshot_keeps_active_and_hidden_pairs_without_stealing_focus() {
    let mut source = source();
    let expected = source.clone();
    let saved = source.profile_layout(profile(1)).unwrap();
    source
        .dispatch(SetSplit {
            window_id: window(4),
            split: None,
        })
        .unwrap();
    assert_ne!(saved, source.profile_layout(profile(1)).unwrap());

    let mut target = registered();
    add(
        &mut target,
        2,
        8,
        [81, 82, 83],
        Split::new([tab(83), tab(81)], Axis::Horizontal, 75).unwrap(),
    );
    target
        .dispatch(ReportWindowFocus {
            window_id: window(8),
            focused: true,
        })
        .unwrap();
    let other = target.profile_layout(profile(2)).unwrap();
    target.restore_profile_snapshot(profile(1), &saved).unwrap();
    for id in [window(2), window(4)] {
        assert_eq!(target.window(id), expected.window(id));
    }
    assert_eq!(target.profile_layout(profile(1)).unwrap(), saved);
    assert_eq!(target.profile_layout(profile(2)).unwrap(), other);
    assert_eq!(target.focused_window(), Some(window(8)));
    assert_eq!(
        saved
            .lazy_candidates(&target, &Registry::default())
            .collect::<Vec<_>>(),
        [(window(2), tab(23)), (window(4), tab(41))]
    );

    target
        .dispatch(CloseTab {
            window_id: window(4),
            tab_id: tab(41),
        })
        .unwrap();
    let survivor = target.window(window(4)).unwrap();
    assert_eq!(survivor.active_tab(), Some(tab(43)));
    assert_eq!(survivor.split(), None);
}

#[test]
fn the_windows_only_entry_point_does_not_infer_splits_from_tab_order() {
    let saved = source().profile_layout(profile(1)).unwrap();
    let mut target = registered();
    target
        .restore_profile_layout(profile(1), saved.windows())
        .unwrap();
    assert_eq!(
        target.profile_layout(profile(1)).unwrap().windows(),
        saved.windows()
    );
    for id in [window(2), window(4)] {
        assert!(target.window(id).unwrap().split().is_none());
    }
}

#[test]
fn a_late_conflict_does_not_publish_an_earlier_pair_or_change_another_profile() {
    let saved = source().profile_layout(profile(1)).unwrap();
    let mut target = registered();
    add(
        &mut target,
        2,
        9,
        [91, 92, 43],
        Split::new([tab(91), tab(43)], Axis::Horizontal, 33).unwrap(),
    );
    let before = target.clone();
    assert_eq!(
        target.restore_profile_snapshot(profile(2), &saved),
        Err(RestoreLayoutError::ProfileMismatch)
    );
    assert_eq!(target, before);
    assert_eq!(
        target.restore_profile_snapshot(profile(1), &saved),
        Err(RestoreLayoutError::Domain(DuplicateTabId))
    );
    assert_eq!(target, before);
}
