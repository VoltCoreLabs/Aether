use browser_domain::{
    BrowserCommand::{
        self, ActivateTab, CloseTab, CloseTabRange, CloseWindow, CreateFolder,
        CreatePrivateProfile, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        RemoveEmptyFolder, RestoreClosedTab, SetSplit, SetTabFolder,
    },
    BrowserError::{
        DuplicateFolderId, FolderNotEmpty, FolderNotFound, FolderWorkspaceMismatch, PrivateProfile,
        TabNotFound, TabNotInWindow,
    },
    BrowserEvent::TabFolderSet,
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
    session::RestoreLayoutError::Domain,
    split::{Axis, Split},
};

fn owner(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}
fn space(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}
fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}
fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}
fn folder(n: u64) -> FolderId {
    FolderId::new(n).unwrap()
}

fn registered(profile: ProfileId) -> BrowserState {
    let mut state = BrowserState::default();
    for (id, workspace_id) in [
        (profile, space(1)),
        (profile, space(2)),
        (owner(9), space(9)),
    ] {
        if state.profile(id).is_none() {
            state
                .dispatch(CreateProfile {
                    id,
                    name: "Profile".into(),
                })
                .unwrap();
        }
        state
            .dispatch(CreateWorkspace {
                id: workspace_id,
                profile_id: id,
                name: "Workspace".into(),
            })
            .unwrap();
    }
    state
}

fn add_folder(state: &mut BrowserState, profile_id: ProfileId, workspace_id: WorkspaceId, id: u64) {
    state
        .dispatch(CreateFolder {
            id: folder(id),
            profile_id,
            workspace_id,
            parent: None,
            name: "Folder".into(),
        })
        .unwrap();
}

fn open(
    state: &mut BrowserState,
    window_id: WindowId,
    profile_id: ProfileId,
    workspace_id: WorkspaceId,
    tabs: impl Iterator<Item = TabId>,
) {
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        })
        .unwrap();
    for id in tabs {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
}

fn placement(n: u64, destination: Option<u64>) -> BrowserCommand {
    SetTabFolder {
        window_id: window(1),
        tab_id: tab(n),
        folder_id: destination.map(folder),
    }
}

fn remove(n: u64) -> BrowserCommand {
    RemoveEmptyFolder {
        id: folder(n),
        profile_id: owner(1),
        workspace_id: space(1),
    }
}

fn bound(state: &BrowserState, id: ProfileId) -> ProfileBindings {
    let storage = ProfileStorageId::from_uuid_bits(1).unwrap();
    ProfileCatalog::from_entries([(storage, "Profile".into())])
        .unwrap()
        .bind_profiles(state, [(storage, id)])
        .unwrap()
}

#[test]
fn exact_live_placement_and_explicit_root_replay_without_reordering() {
    let mut state = registered(owner(1));
    open(&mut state, window(1), owner(1), space(1), (1..=3).map(tab));
    open(
        &mut state,
        window(9),
        owner(9),
        space(9),
        [tab(9)].into_iter(),
    );
    add_folder(&mut state, owner(1), space(1), 1);
    add_folder(&mut state, owner(1), space(2), 2);
    add_folder(&mut state, owner(9), space(9), 9);
    state
        .dispatch(ActivateTab {
            window_id: window(1),
            tab_id: tab(1),
        })
        .unwrap();
    state
        .dispatch(SetSplit {
            window_id: window(1),
            split: Split::new([tab(1), tab(2)], Axis::Horizontal, 60),
        })
        .unwrap();
    let original = state.clone();
    let mut replay = state.clone();
    let events = state.dispatch(placement(1, Some(1))).unwrap();
    assert_eq!(
        events,
        [TabFolderSet {
            window_id: window(1),
            tab_id: tab(1),
            folder_id: Some(folder(1))
        }]
    );
    replay.reduce(events[0].clone()).unwrap();
    assert_eq!(state, replay);
    let live = state.window(window(1)).unwrap();
    let before = original.window(window(1)).unwrap();
    assert_eq!(live.tab_folder(tab(1)), Some(folder(1)));
    assert_eq!(live.tabs(), before.tabs());
    assert!(live.tabs_by_recency().eq(before.tabs_by_recency()));
    assert_eq!(live.split(), before.split());
    assert_eq!(state.window(window(9)), original.window(window(9)));

    for (tab_id, destination, error) in [
        (tab(1), folder(2), FolderWorkspaceMismatch),
        (tab(1), folder(9), FolderWorkspaceMismatch),
        (tab(1), folder(77), FolderNotFound),
        (tab(9), folder(1), TabNotInWindow),
        (tab(77), folder(1), TabNotFound),
    ] {
        let before = state.clone();
        assert_eq!(
            state.dispatch(SetTabFolder {
                window_id: window(1),
                tab_id,
                folder_id: Some(destination)
            }),
            Err(error)
        );
        assert_eq!(state, before);
        assert_eq!(
            replay.reduce(TabFolderSet {
                window_id: window(1),
                tab_id,
                folder_id: Some(destination)
            }),
            Err(error)
        );
        assert_eq!(replay, before);
    }
    assert_eq!(state.dispatch(remove(1)), Err(FolderNotEmpty));
    for event in state.dispatch(placement(1, None)).unwrap() {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, original);
    assert_eq!(state, replay);
    state.dispatch(remove(1)).unwrap();
}

#[test]
fn closing_and_restoring_keep_placement_but_a_new_open_does_not_inherit_it() {
    let mut state = registered(owner(1));
    open(
        &mut state,
        window(1),
        owner(1),
        space(1),
        [tab(1)].into_iter(),
    );
    add_folder(&mut state, owner(1), space(1), 1);
    state.dispatch(placement(1, Some(1))).unwrap();
    let mut replay = state.clone();
    for command in [
        CloseTab {
            window_id: window(1),
            tab_id: tab(1),
        },
        RestoreClosedTab {
            window_id: window(1),
            tab_id: tab(1),
        },
        CloseTab {
            window_id: window(1),
            tab_id: tab(1),
        },
    ] {
        for event in state.dispatch(command).unwrap() {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        assert_eq!(
            state.window(window(1)).unwrap().tab_folder(tab(1)),
            Some(folder(1))
        );
        let before = state.clone();
        assert_eq!(state.dispatch(remove(1)), Err(FolderNotEmpty));
        assert_eq!(state, before);
    }
    for event in state
        .dispatch(OpenTab {
            id: tab(1),
            window_id: window(1),
        })
        .unwrap()
    {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
    assert_eq!(state.window(window(1)).unwrap().tab_folder(tab(1)), None);
    state.dispatch(remove(1)).unwrap();
}

#[test]
fn bounded_range_close_forgets_only_evicted_recent_placements() {
    let mut state = registered(owner(1));
    open(&mut state, window(1), owner(1), space(1), (1..=23).map(tab));
    for (t, destination) in [(23, 1), (1, 2), (22, 3)] {
        add_folder(&mut state, owner(1), space(1), destination);
        state.dispatch(placement(t, Some(destination))).unwrap();
    }
    state
        .dispatch(CloseTab {
            window_id: window(1),
            tab_id: tab(23),
        })
        .unwrap();
    let mut replay = state.clone();
    for event in state
        .dispatch(CloseTabRange {
            window_id: window(1),
            tabs: (1..=22).map(tab).collect(),
        })
        .unwrap()
    {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
    let live = state.window(window(1)).unwrap();
    assert_eq!(
        live.recently_closed(),
        &(3..=22).rev().map(tab).collect::<Vec<_>>()
    );
    assert_eq!(live.tab_folder(tab(1)), None);
    assert_eq!(live.tab_folder(tab(23)), None);
    assert_eq!(live.tab_folder(tab(22)), Some(folder(3)));
    state.dispatch(remove(1)).unwrap();
    state.dispatch(remove(2)).unwrap();
    assert_eq!(state.dispatch(remove(3)), Err(FolderNotEmpty));
    state
        .dispatch(CloseWindow {
            window_id: window(1),
        })
        .unwrap();
    state.dispatch(remove(3)).unwrap();
}

#[test]
fn full_and_bound_snapshots_restore_placement_or_fail_atomically() {
    let mut source = registered(owner(1));
    open(&mut source, window(1), owner(1), space(1), (1..=3).map(tab));
    for (t, destination) in [(1, 1), (3, 2)] {
        add_folder(&mut source, owner(1), space(1), destination);
        source.dispatch(placement(t, Some(destination))).unwrap();
    }
    source
        .dispatch(CloseTab {
            window_id: window(1),
            tab_id: tab(3),
        })
        .unwrap();
    let snapshot = source.profile_layout(owner(1)).unwrap();

    let mut target = registered(owner(1));
    open(
        &mut target,
        window(9),
        owner(9),
        space(9),
        [tab(9)].into_iter(),
    );
    let foreign = target.window(window(9)).unwrap().clone();
    target
        .restore_profile_snapshot(owner(1), &snapshot)
        .unwrap();
    assert_eq!(target.profile_layout(owner(1)).unwrap(), snapshot);
    assert_eq!(target.window(window(9)), Some(&foreign));
    assert!(target.tab(tab(3)).is_none());
    assert_eq!(target.dispatch(remove(2)), Err(FolderNotEmpty));
    target
        .dispatch(RestoreClosedTab {
            window_id: window(1),
            tab_id: tab(3),
        })
        .unwrap();
    assert_eq!(
        target.window(window(1)).unwrap().tab_folder(tab(3)),
        Some(folder(2))
    );

    let bound_snapshot = source
        .capture_bound_profile_layout(&bound(&source, owner(1)), owner(1))
        .unwrap();
    let mut new_opening = registered(owner(2));
    let bindings = bound(&new_opening, owner(2));
    new_opening
        .restore_bound_profile_layout(&bindings, owner(2), &bound_snapshot)
        .unwrap();
    assert_eq!(
        new_opening.window(window(1)).unwrap().tab_folder(tab(1)),
        Some(folder(1))
    );
    assert_eq!(
        new_opening.window(window(1)).unwrap().tab_folder(tab(3)),
        Some(folder(2))
    );
    assert!(new_opening.tab(tab(3)).is_none());

    let mut retired = registered(owner(1));
    open(
        &mut retired,
        window(9),
        owner(9),
        space(9),
        [tab(9)].into_iter(),
    );
    add_folder(&mut retired, owner(1), space(1), 2);
    retired.dispatch(remove(2)).unwrap();
    let before = retired.clone();
    assert_eq!(
        retired.restore_profile_snapshot(owner(1), &snapshot),
        Err(Domain(DuplicateFolderId))
    );
    assert_eq!(retired, before);
    assert!(retired.window(window(1)).is_none());
    assert!(retired.folder(folder(1)).is_none());

    let mut windows_only = registered(owner(1));
    windows_only
        .restore_profile_layout(owner(1), snapshot.windows())
        .unwrap();
    assert_eq!(
        windows_only.window(window(1)).unwrap().tab_folder(tab(1)),
        None
    );
    assert_eq!(
        windows_only.window(window(1)).unwrap().tab_folder(tab(3)),
        None
    );
}

#[test]
fn private_placement_is_ephemeral_and_never_enters_a_snapshot() {
    let mut state = BrowserState::default();
    state
        .dispatch(CreatePrivateProfile {
            id: owner(1),
            name: "Private fixture".into(),
        })
        .unwrap();
    state
        .dispatch(CreateWorkspace {
            id: space(1),
            profile_id: owner(1),
            name: "Workspace".into(),
        })
        .unwrap();
    open(
        &mut state,
        window(1),
        owner(1),
        space(1),
        [tab(1)].into_iter(),
    );
    add_folder(&mut state, owner(1), space(1), 1);
    state.dispatch(placement(1, Some(1))).unwrap();
    assert!(matches!(
        state.profile_layout(owner(1)),
        Err(PrivateProfile)
    ));
    state
        .dispatch(CloseWindow {
            window_id: window(1),
        })
        .unwrap();
    assert!(state.window(window(1)).is_none() && state.folder(folder(1)).is_none());
}
