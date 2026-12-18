use std::num::NonZeroU128;

use browser_domain::{
    BrowserCommand::{
        CloseWindow, CreatePrivateProfile, CreateProfile, CreateWorkspace, MoveWorkspace,
        OpenWindow, RemoveEmptyWorkspace, RenameWorkspace,
    },
    BrowserError, BrowserEvent, BrowserState, ProfileId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}
fn space(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}
fn issued(owner: u128, key: u128) -> (ProfileStorageId, NonZeroU128) {
    (
        ProfileStorageId::from_uuid_bits(owner).unwrap(),
        NonZeroU128::new(key).unwrap(),
    )
}

fn setup() -> (BrowserState, Vec<BrowserEvent>) {
    let mut state = BrowserState::default();
    let mut events = Vec::new();
    for command in [
        CreateProfile {
            id: profile(1),
            name: "Regular A".into(),
        },
        CreateProfile {
            id: profile(2),
            name: "Regular B".into(),
        },
        CreatePrivateProfile {
            id: profile(3),
            name: "Private".into(),
        },
        CreateWorkspace {
            id: space(2),
            profile_id: profile(1),
            name: "Legacy".into(),
        },
        CreateWorkspace {
            id: space(4),
            profile_id: profile(3),
            name: "Ephemeral".into(),
        },
    ] {
        events.extend(state.dispatch(command).unwrap());
    }
    (state, events)
}

fn bindings(state: &BrowserState) -> ProfileBindings {
    let [a, b] = [11, 22].map(|n| issued(n, 1).0);
    ProfileCatalog::from_entries([(a, "A".into()), (b, "B".into())])
        .unwrap()
        .bind_profiles(state, [(a, profile(1)), (b, profile(2))])
        .unwrap()
}

fn alternate(state: &BrowserState, id: ProfileId, owner: u128) -> ProfileBindings {
    let storage = issued(owner, 1).0;
    ProfileCatalog::from_entries([(storage, "Explicit test binding".into())])
        .unwrap()
        .bind_profiles(state, [(storage, id)])
        .unwrap()
}

#[test]
fn rename_and_order_preserve_catalog_identity_and_replay_does_not_grant_access() {
    let (mut state, mut events) = setup();
    let proof = bindings(&state);
    let pair = issued(11, 8);
    events.push(
        state
            .create_catalog_workspace(&proof, profile(1), space(1), "Original".into(), pair)
            .unwrap(),
    );
    for command in [
        RenameWorkspace {
            id: space(1),
            profile_id: profile(1),
            name: "  Renamed  ".into(),
        },
        MoveWorkspace {
            profile_id: profile(1),
            workspace_id: space(1),
            before: Some(space(2)),
        },
    ] {
        events.extend(state.dispatch(command).unwrap());
    }
    assert_eq!(state.workspace(space(1)).unwrap().name(), "Renamed");
    assert_eq!(
        state.profile(profile(1)).unwrap().workspace_ids(),
        &[space(1), space(2)]
    );
    assert_eq!(
        state.workspace_catalog_anchor(&proof, profile(1), space(1)),
        Ok(Some(pair))
    );
    assert_eq!(
        state.workspace_catalog_anchor(&proof, profile(1), space(2)),
        Ok(None)
    );
    assert_eq!(
        state
            .clone()
            .workspace_catalog_anchor(&proof, profile(1), space(1)),
        Ok(Some(pair))
    );

    let mut replay = BrowserState::default();
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(replay, state);
    assert_eq!(
        replay.workspace_catalog_anchor(&proof, profile(1), space(1)),
        Err(BrowserError::WorkspaceBindingUnverified)
    );
    assert_eq!(
        replay.workspace_catalog_anchor(&bindings(&replay), profile(1), space(1)),
        Ok(Some(pair))
    );
}

#[test]
fn occupied_removal_cannot_retire_the_key_but_empty_removal_does_on_replay_too() {
    let (mut state, mut events) = setup();
    let proof = bindings(&state);
    let pair = issued(11, 8);
    events.push(
        state
            .create_catalog_workspace(&proof, profile(1), space(1), "Owned".into(), pair)
            .unwrap(),
    );
    let window = WindowId::new(1).unwrap();
    events.extend(
        state
            .dispatch(OpenWindow {
                id: window,
                profile_id: profile(1),
                workspace_id: space(1),
            })
            .unwrap(),
    );
    let before = state.clone();
    let remove = RemoveEmptyWorkspace {
        profile_id: profile(1),
        workspace_id: space(1),
    };
    assert_eq!(
        state.dispatch(remove.clone()),
        Err(BrowserError::WorkspaceNotEmpty)
    );
    assert_eq!(state, before);
    assert_eq!(
        state.workspace_catalog_anchor(&proof, profile(1), space(1)),
        Ok(Some(pair))
    );
    assert_eq!(
        state.create_catalog_workspace(&proof, profile(1), space(5), "Duplicate".into(), pair),
        Err(BrowserError::WorkspaceAnchorInUse)
    );

    events.extend(state.dispatch(CloseWindow { window_id: window }).unwrap());
    events.extend(state.dispatch(remove).unwrap());
    let without = state.clone();
    let competing = alternate(&state, profile(2), 11);
    assert_eq!(
        state.create_catalog_workspace(
            &competing,
            profile(2),
            space(5),
            "Cannot adopt this catalog".into(),
            issued(11, 9)
        ),
        Err(BrowserError::WorkspaceStorageMismatch)
    );

    assert_eq!(
        state.create_catalog_workspace(&proof, profile(1), space(5), "Not reused".into(), pair),
        Err(BrowserError::WorkspaceAnchorRetired)
    );
    assert_eq!(
        state.create_catalog_workspace(
            &proof,
            profile(1),
            space(1),
            "Old runtime ID".into(),
            issued(11, 9)
        ),
        Err(BrowserError::DuplicateWorkspaceId)
    );
    assert_eq!(state, without);

    let mut replay = BrowserState::default();
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(replay, state);
    let fresh_binding = bindings(&replay);
    assert_eq!(
        replay.create_catalog_workspace(
            &fresh_binding,
            profile(1),
            space(5),
            "Still retired".into(),
            pair
        ),
        Err(BrowserError::WorkspaceAnchorRetired)
    );
    assert_eq!(replay, without);
    state
        .create_catalog_workspace(&proof, profile(1), space(5), "Fresh".into(), issued(11, 9))
        .unwrap();
    assert_eq!(
        state.profile(profile(1)).unwrap().workspace_ids(),
        &[space(2), space(5)]
    );
}

#[test]
fn same_numeric_key_is_profile_scoped_and_wrong_binding_changes_nothing() {
    let (mut state, _) = setup();
    let proof = bindings(&state);
    state
        .create_catalog_workspace(
            &proof,
            profile(1),
            space(1),
            "Owned A".into(),
            issued(11, 8),
        )
        .unwrap();
    state
        .create_catalog_workspace(
            &proof,
            profile(2),
            space(3),
            "Owned B".into(),
            issued(22, 8),
        )
        .unwrap();
    assert_eq!(
        state.workspace_catalog_anchor(&proof, profile(2), space(3)),
        Ok(Some(issued(22, 8)))
    );
    let before = state.clone();
    assert_eq!(
        state.workspace_catalog_anchor(&proof, profile(2), space(1)),
        Err(BrowserError::WorkspaceProfileMismatch)
    );
    assert_eq!(
        state.create_catalog_workspace(
            &proof,
            profile(1),
            space(5),
            "Foreign".into(),
            issued(22, 9)
        ),
        Err(BrowserError::WorkspaceStorageMismatch)
    );
    let alias = alternate(&state, profile(2), 11);
    assert_eq!(
        state.create_catalog_workspace(&alias, profile(2), space(5), "Alias".into(), issued(11, 9)),
        Err(BrowserError::WorkspaceStorageMismatch)
    );
    assert_eq!(
        state.workspace_catalog_anchor(&alias, profile(2), space(3)),
        Err(BrowserError::WorkspaceStorageMismatch)
    );
    assert_eq!(
        state.create_catalog_workspace(
            &proof,
            profile(3),
            space(5),
            "Private not catalogued".into(),
            issued(11, 9)
        ),
        Err(BrowserError::WorkspaceBindingUnverified)
    );
    assert_eq!(
        state.reduce(BrowserEvent::CatalogWorkspaceCreated {
            id: space(5),
            profile_id: profile(3),
            name: "Private event rejected".into(),
            issued_anchor: issued(11, 9),
        }),
        Err(BrowserError::PrivateProfile)
    );
    let (mut independent, _) = setup();
    assert_eq!(
        independent.workspace_catalog_anchor(&proof, profile(1), space(2)),
        Err(BrowserError::WorkspaceBindingUnverified)
    );
    assert_eq!(state, before);

    assert_eq!(
        independent.create_catalog_workspace(
            &proof,
            profile(1),
            space(6),
            "Not a live proof".into(),
            issued(11, 9)
        ),
        Err(BrowserError::WorkspaceBindingUnverified)
    );
    assert!(independent.workspace(space(6)).is_none());

    assert!(state.workspace(space(4)).is_some());
}
