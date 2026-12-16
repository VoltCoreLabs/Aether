use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile, CreateWorkspace},
    BrowserState, ProfileId, WorkspaceId,
    profile_catalog::{ProfileBindingError, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn storage(n: u128) -> ProfileStorageId {
    ProfileStorageId::from_uuid_bits(n).unwrap()
}

fn catalog() -> ProfileCatalog {
    ProfileCatalog::from_entries([
        (storage(1), "Profile".into()),
        (storage(2), "Profile".into()),
    ])
    .unwrap()
}

fn regular() -> browser_domain::BrowserCommand {
    CreateProfile {
        id: profile(1),
        name: "Profile".into(),
    }
}

#[test]
fn existing_openings_survive_a_transaction_clone_but_not_independent_creation_or_replay() {
    let mut original = BrowserState::default();
    let events = original.dispatch(regular()).unwrap();
    let mut independent = BrowserState::default();
    independent.dispatch(regular()).unwrap();
    let mut replay = BrowserState::default();
    for event in events {
        replay.reduce(event).unwrap();
    }
    let mut staged = original.clone();
    assert_eq!(original, independent);
    assert_eq!(original, replay);

    let catalog = catalog();
    let bound = catalog
        .bind_profiles(&original, [(storage(2), profile(1))])
        .unwrap();
    for state in [&original, &staged] {
        assert_eq!(bound.storage_id_in(state, profile(1)), Some(storage(2)));
    }
    for state in [&independent, &replay] {
        assert_eq!(bound.storage_id_in(state, profile(1)), None);
        assert!(bound.storage_id_in(state, profile(9)).is_none());
    }
    assert_eq!(bound.storage_id(profile(1)), Some(storage(2)));
    assert_eq!(bound.live_id(storage(2)), Some(profile(1)));

    staged
        .dispatch(CreateWorkspace {
            id: WorkspaceId::new(1).unwrap(),
            profile_id: profile(1),
            name: "Workspace".into(),
        })
        .unwrap();
    assert_eq!(bound.storage_id_in(&staged, profile(1)), Some(storage(2)));
    assert_eq!(bound.storage_id_in(&original, profile(1)), Some(storage(2)));
    let replayed = catalog
        .bind_profiles(&replay, [(storage(2), profile(1))])
        .unwrap();
    assert_eq!(
        replayed.storage_id_in(&replay, profile(1)),
        Some(storage(2))
    );
    assert_eq!(replayed.storage_id_in(&original, profile(1)), None);
}

#[test]
fn independent_openings_after_a_clone_do_not_inherit_bindings() {
    let mut left = BrowserState::default();
    left.dispatch(regular()).unwrap();
    let mut right = left.clone();
    for state in [&mut left, &mut right] {
        state
            .dispatch(CreateProfile {
                id: profile(2),
                name: "Profile".into(),
            })
            .unwrap();
    }
    assert_eq!(left, right);
    let bound = catalog()
        .bind_profiles(&left, [(storage(1), profile(1)), (storage(2), profile(2))])
        .unwrap();
    assert_eq!(bound.storage_id_in(&right, profile(1)), Some(storage(1)));
    assert_eq!(bound.storage_id_in(&right, profile(2)), None);
    assert_eq!(bound.storage_id_in(&left, profile(2)), Some(storage(2)));
}

#[test]
fn private_missing_and_unbound_profiles_do_not_turn_into_verified_bindings() {
    let mut regular_state = BrowserState::default();
    regular_state.dispatch(regular()).unwrap();
    regular_state
        .dispatch(CreateProfile {
            id: profile(2),
            name: "Profile".into(),
        })
        .unwrap();
    let catalog = catalog();
    let bound = catalog
        .bind_profiles(&regular_state, [(storage(1), profile(1))])
        .unwrap();
    assert_eq!(bound.storage_id_in(&regular_state, profile(2)), None);
    assert_eq!(
        bound.storage_id_in(&BrowserState::default(), profile(1)),
        None
    );

    let mut private_state = BrowserState::default();
    private_state
        .dispatch(CreatePrivateProfile {
            id: profile(1),
            name: "Profile".into(),
        })
        .unwrap();
    private_state
        .dispatch(CreateProfile {
            id: profile(2),
            name: "Profile".into(),
        })
        .unwrap();
    let before = private_state.clone();
    assert_eq!(bound.storage_id_in(&private_state, profile(1)), None);
    assert_eq!(
        catalog
            .bind_profiles(
                &private_state,
                [(storage(2), profile(2)), (storage(1), profile(1))]
            )
            .unwrap_err(),
        ProfileBindingError::PrivateProfile(profile(1))
    );
    assert_eq!(private_state, before);
    assert_eq!(
        bound.storage_id_in(&regular_state, profile(1)),
        Some(storage(1))
    );
}
