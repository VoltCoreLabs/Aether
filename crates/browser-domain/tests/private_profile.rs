use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile, CreateWorkspace, OpenTab, OpenWindow},
    BrowserError::{DuplicateProfileId, EmptyName, PrivateProfile},
    BrowserEvent::{PrivateProfileCreated, ProfileCreated},
    BrowserState, ProfileId, ProfileMode, TabId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindingError, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
    registry::{Registry, RegistryError, ViewId},
    session::RestoreLayoutError,
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn storage(n: u128) -> ProfileStorageId {
    ProfileStorageId::from_uuid_bits(n).unwrap()
}

fn register(state: &mut BrowserState, n: u64, mode: ProfileMode) {
    let id = profile(n);
    let name = "Same".into();
    let command = match mode {
        ProfileMode::Regular => CreateProfile { id, name },
        ProfileMode::Private => CreatePrivateProfile { id, name },
    };
    state.dispatch(command).unwrap();
    state
        .dispatch(CreateWorkspace {
            id: WorkspaceId::new(n).unwrap(),
            profile_id: id,
            name: "Space".into(),
        })
        .unwrap();
}

fn open(state: &mut BrowserState, n: u64) {
    let window_id = WindowId::new(n).unwrap();
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id: profile(n),
            workspace_id: WorkspaceId::new(n).unwrap(),
        })
        .unwrap();
    state
        .dispatch(OpenTab {
            id: TabId::new(n).unwrap(),
            window_id,
        })
        .unwrap();
}

#[test]
fn creation_and_replay_keep_modes_distinct_and_ids_cannot_be_reclassified() {
    let mut state = BrowserState::default();
    let mut replay = state.clone();
    let regular = profile(1);
    let private = profile(2);
    for command in [
        CreateProfile {
            id: regular,
            name: "Same".into(),
        },
        CreatePrivateProfile {
            id: private,
            name: " Same ".into(),
        },
    ] {
        for event in state.dispatch(command).unwrap() {
            replay.reduce(event).unwrap();
        }
    }
    assert_eq!(state, replay);
    assert_eq!(state.profile(regular).unwrap().mode(), ProfileMode::Regular);
    assert_eq!(state.profile(private).unwrap().mode(), ProfileMode::Private);
    assert_eq!(state.profile(private).unwrap().name(), "Same");
    for event in [
        PrivateProfileCreated {
            id: regular,
            name: "Changed".into(),
        },
        ProfileCreated {
            id: private,
            name: "Changed".into(),
        },
    ] {
        assert_eq!(state.reduce(event), Err(DuplicateProfileId));
        assert_eq!(state, replay);
    }
    assert_eq!(
        state.dispatch(CreatePrivateProfile {
            id: profile(3),
            name: " \t ".into()
        }),
        Err(EmptyName)
    );
    assert_eq!(state, replay);
}

#[test]
fn a_private_profile_cannot_be_bound_or_included_in_a_regular_snapshot() {
    let mut state = BrowserState::default();
    register(&mut state, 1, ProfileMode::Regular);
    open(&mut state, 1);
    let regular = state.profile_layout(profile(1)).unwrap();
    register(&mut state, 2, ProfileMode::Private);
    open(&mut state, 2);
    let before = state.clone();
    let catalog =
        ProfileCatalog::from_entries([(storage(1), "Same".into()), (storage(2), "Same".into())])
            .unwrap();
    assert_eq!(
        catalog
            .bind_profiles(&state, [(storage(1), profile(1)), (storage(2), profile(2))])
            .unwrap_err(),
        ProfileBindingError::PrivateProfile(profile(2))
    );
    let bindings = catalog
        .bind_profiles(&state, [(storage(2), profile(1))])
        .unwrap();
    assert_eq!(bindings.storage_id(profile(1)), Some(storage(2)));
    assert_eq!(bindings.storage_id(profile(2)), None);
    assert_eq!(state.profile_layout(profile(1)).unwrap(), regular);
    assert_eq!(state.profile_layout(profile(2)), Err(PrivateProfile));
    assert_eq!(state, before);
}

#[test]
fn matching_ids_do_not_allow_restore_into_an_empty_private_profile() {
    let mut regular = BrowserState::default();
    register(&mut regular, 1, ProfileMode::Regular);
    let mut target = BrowserState::default();
    register(&mut target, 1, ProfileMode::Private);
    let before = target.clone();
    assert_eq!(target.profile_layout(profile(1)), Err(PrivateProfile));
    for populated in [false, true] {
        if populated {
            open(&mut regular, 1);
        }
        let snapshot = regular.profile_layout(profile(1)).unwrap();
        let error = Err(RestoreLayoutError::Domain(PrivateProfile));
        assert_eq!(
            target.restore_profile_layout(profile(1), snapshot.windows()),
            error
        );
        assert_eq!(target, before);
        assert_eq!(
            target.restore_profile_snapshot(profile(1), &snapshot),
            error
        );
        assert_eq!(target, before);
    }
}

#[test]
fn private_selections_cannot_consume_or_replace_a_regular_lazy_request() {
    let mut regular = BrowserState::default();
    let mut private = BrowserState::default();
    register(&mut regular, 1, ProfileMode::Regular);
    register(&mut private, 1, ProfileMode::Private);
    open(&mut regular, 1);
    open(&mut private, 1);
    let saved = regular.profile_layout(profile(1)).unwrap();
    let pair = saved.active_tabs().next().unwrap();
    let view = ViewId::new(1).unwrap();
    let mut registry = Registry::default();
    let request = saved
        .begin_lazy_binding(&regular, &mut registry, pair)
        .unwrap();
    assert_eq!(saved.lazy_candidates(&private, &registry).next(), None);
    assert!(matches!(
        saved.begin_lazy_binding(&private, &mut registry, pair),
        Err(RegistryError::Stale)
    ));
    assert_eq!(
        saved.bind_lazy_candidate(&private, &mut registry, &request, view),
        Err(RegistryError::Stale)
    );
    assert!(registry.lookup(view).is_none());
    let bound = saved
        .bind_lazy_candidate(&regular, &mut registry, &request, view)
        .unwrap();
    assert_eq!(bound.tab(), pair.1);
    // Live, non-restore binding is independent of the snapshot policy.
    let mut separate = Registry::default();
    let live = separate.bind(&private, pair.0, pair.1, view).unwrap();
    assert_eq!(live.tab(), pair.1);
}
