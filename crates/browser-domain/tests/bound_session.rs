use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreatePrivateProfile, CreateProfile, CreateWorkspace, MoveWorkspace,
        OpenTab, OpenWindow, ReportWindowFocus, SetSplit,
    },
    BrowserError::DuplicateTabId,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
    session::{BoundLayoutError, BoundProfileLayout, RestoreLayoutError},
    split::{Axis, Split},
};

fn profile(n: u64) -> ProfileId {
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

fn binding(state: &BrowserState, owner: u64, code: u128) -> ProfileBindings {
    let storage = ProfileStorageId::from_uuid_bits(code).unwrap();
    ProfileCatalog::from_entries([(storage, "Profile".into())])
        .unwrap()
        .bind_profiles(state, [(storage, profile(owner))])
        .unwrap()
}

fn setup(owner: u64, private: bool, workspaces: &[u64]) -> BrowserState {
    let mut state = BrowserState::default();
    let id = profile(owner);
    let name = "Same".into();
    let command = if private {
        CreatePrivateProfile { id, name }
    } else {
        CreateProfile { id, name }
    };
    state.dispatch(command).unwrap();
    for &n in workspaces {
        state
            .dispatch(CreateWorkspace {
                id: space(n),
                profile_id: id,
                name: "Workspace".into(),
            })
            .unwrap();
    }
    state
}

fn open(state: &mut BrowserState, owner: u64, w: u64, n: u64, tabs: &[u64]) {
    let window_id = window(n);
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id: profile(owner),
            workspace_id: space(w),
        })
        .unwrap();
    for &t in tabs {
        state
            .dispatch(OpenTab {
                id: tab(t),
                window_id,
            })
            .unwrap();
    }
}

fn source() -> (BrowserState, ProfileBindings) {
    let mut state = setup(1, false, &[8, 9, 10]);
    let first = window(20);
    open(&mut state, 1, 8, 20, &[21, 22, 23, 24]);
    open(&mut state, 1, 9, 40, &[41, 42]);
    for command in [
        MoveWorkspace {
            profile_id: profile(1),
            workspace_id: space(10),
            before: Some(space(8)),
        },
        CloseTab {
            window_id: first,
            tab_id: tab(24),
        },
        ActivateTab {
            window_id: first,
            tab_id: tab(21),
        },
        ActivateTab {
            window_id: first,
            tab_id: tab(23),
        },
        SetSplit {
            window_id: first,
            split: Split::new([tab(22), tab(21)], Axis::Vertical, 35),
        },
        SetSplit {
            window_id: window(40),
            split: Split::new([tab(41), tab(42)], Axis::Horizontal, 70),
        },
    ] {
        state.dispatch(command).unwrap();
    }
    let bindings = binding(&state, 1, 1);
    (state, bindings)
}

fn saved() -> BoundProfileLayout {
    let (state, bindings) = source();
    state
        .capture_bound_profile_layout(&bindings, profile(1))
        .unwrap()
}

#[test]
fn the_same_storage_identity_restores_the_full_snapshot_into_a_new_live_profile() {
    let (source, source_binding) = source();
    let old = source.profile_layout(profile(1)).unwrap();
    let saved = source
        .capture_bound_profile_layout(&source_binding, profile(1))
        .unwrap();
    let mut current = setup(9, false, &[9, 8, 10]);
    let current_binding = binding(&current, 9, 1);
    assert_eq!(
        current.restore_profile_snapshot(profile(9), &old),
        Err(RestoreLayoutError::ProfileMismatch),
    );
    current
        .restore_bound_profile_layout(&current_binding, profile(9), &saved)
        .unwrap();
    let restored = current.profile_layout(profile(9)).unwrap();
    assert_eq!(restored.windows(), old.windows());
    assert_eq!(restored.workspace_ids(), &[space(10), space(8), space(9)]);
    assert_eq!(restored.workspace_ids(), old.workspace_ids());
    assert_eq!(restored.profile_id(), profile(9));
    for n in [20, 40] {
        let w = current.window(window(n)).unwrap();
        assert_eq!(w.profile_id(), profile(9));
        assert_eq!(w.split(), source.window(window(n)).unwrap().split());
    }
    let hidden = current.window(window(20)).unwrap();
    assert_eq!(hidden.active_tab(), Some(tab(23)));
    assert_eq!(
        hidden.tabs_by_recency().collect::<Vec<_>>(),
        [tab(23), tab(21), tab(22)]
    );
    assert_eq!(hidden.recently_closed(), &[tab(24)]);
    assert!(current.tab(tab(24)).is_none());
    assert_eq!(
        current.restore_bound_profile_layout(&current_binding, profile(9), &saved),
        Err(BoundLayoutError::Restore(
            RestoreLayoutError::ProfileHasWindows(profile(9))
        )),
    );
    // The same owned snapshot can still be restored without any ID remap.
    let mut same = setup(1, false, &[8, 9, 10]);
    let same_binding = binding(&same, 1, 1);
    same.restore_bound_profile_layout(&same_binding, profile(1), &saved)
        .unwrap();
    assert_eq!(same.profile_layout(profile(1)).unwrap(), old);
}

#[test]
fn equal_ids_and_names_cannot_replace_the_live_binding_or_storage_identity() {
    let (source, stale) = source();
    let saved = source
        .capture_bound_profile_layout(&stale, profile(1))
        .unwrap();
    let mut unrelated = setup(1, false, &[8, 9, 10]);
    let before = unrelated.clone();
    let different = binding(&unrelated, 1, 2);
    assert!(matches!(
        unrelated.capture_bound_profile_layout(&stale, profile(1)),
        Err(BoundLayoutError::UnverifiedBinding),
    ));
    assert_eq!(
        unrelated.restore_bound_profile_layout(&stale, profile(1), &saved),
        Err(BoundLayoutError::UnverifiedBinding),
    );
    assert_eq!(unrelated, before);
    assert_eq!(
        unrelated.restore_bound_profile_layout(&different, profile(1), &saved),
        Err(BoundLayoutError::DifferentStorage),
    );
    assert_eq!(unrelated, before);
    let mut private = setup(1, true, &[8, 9, 10]);
    let before = private.clone();
    assert!(matches!(
        private.capture_bound_profile_layout(&stale, profile(1)),
        Err(BoundLayoutError::UnverifiedBinding),
    ));
    assert_eq!(
        private.restore_bound_profile_layout(&stale, profile(1), &saved),
        Err(BoundLayoutError::UnverifiedBinding),
    );
    assert_eq!(private, before);
}

#[test]
fn invalid_nested_ids_and_a_late_conflict_do_not_publish_any_changes() {
    let saved = saved();
    let mut missing = setup(9, false, &[8, 10]);
    let before = missing.clone();
    let current = binding(&missing, 9, 1);
    assert_eq!(
        missing.restore_bound_profile_layout(&current, profile(9), &saved),
        Err(BoundLayoutError::Restore(
            RestoreLayoutError::WorkspaceSetMismatch(profile(9))
        )),
    );
    assert_eq!(missing, before);

    let mut target = setup(9, false, &[9, 8, 10]);
    target
        .dispatch(CreateProfile {
            id: profile(2),
            name: "Other".into(),
        })
        .unwrap();
    target
        .dispatch(CreateWorkspace {
            id: space(99),
            profile_id: profile(2),
            name: "Other".into(),
        })
        .unwrap();
    open(&mut target, 2, 99, 60, &[41]);
    target
        .dispatch(ReportWindowFocus {
            window_id: window(60),
            focused: true,
        })
        .unwrap();
    let before = target.clone();
    let current = binding(&target, 9, 1);
    assert_eq!(
        target.restore_bound_profile_layout(&current, profile(9), &saved),
        Err(BoundLayoutError::Restore(RestoreLayoutError::Domain(
            DuplicateTabId
        ))),
    );
    assert_eq!(target, before);
}
