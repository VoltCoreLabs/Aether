use std::{fs, num::NonZeroU128};

use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
    session::codec::CodecError,
};
use browser_platform::{AppRoots, PlatformRoots, WorkspaceRestoreError};
use browser_storage::{WorkspaceCatalogEntry, WorkspaceSessionStore};

fn nz(value: u128) -> NonZeroU128 {
    NonZeroU128::new(value).unwrap()
}
fn owner(n: u128) -> ProfileStorageId {
    ProfileStorageId::from_uuid_bits(n).unwrap()
}
fn catalog() -> Vec<WorkspaceCatalogEntry> {
    [(1, "First"), (2, "Second")]
        .map(|(key, name)| WorkspaceCatalogEntry {
            key: nz(key),
            name: name.into(),
        })
        .into()
}
fn model(
    id: u64,
    storage: ProfileStorageId,
    keys: &[u128],
) -> (BrowserState, ProfileBindings, ProfileId) {
    let mut state = BrowserState::default();
    let profile = ProfileId::new(id).unwrap();
    state
        .dispatch(BrowserCommand::CreateProfile {
            id: profile,
            name: "Regular".into(),
        })
        .unwrap();
    let bindings = ProfileCatalog::from_entries([(storage, "Regular".into())])
        .unwrap()
        .bind_profiles(&state, [(storage, profile)])
        .unwrap();
    for (i, key) in keys.iter().enumerate() {
        state
            .create_catalog_workspace(
                &bindings,
                profile,
                WorkspaceId::new(id * 10 + i as u64 + 1).unwrap(),
                format!("Space {key}"),
                (storage, nz(*key)),
            )
            .unwrap();
    }
    (state, bindings, profile)
}
fn payload(storage: ProfileStorageId) -> Vec<u8> {
    let (mut state, b, p) = model(1, storage, &[1, 2]);
    let w = WindowId::new(73).unwrap();
    let space = state.profile(p).unwrap().workspace_ids()[0];
    state
        .dispatch(BrowserCommand::OpenWindow {
            id: w,
            profile_id: p,
            workspace_id: space,
        })
        .unwrap();
    for n in [30, 31] {
        state
            .dispatch(BrowserCommand::OpenTab {
                id: TabId::new(n).unwrap(),
                window_id: w,
            })
            .unwrap();
    }
    state
        .dispatch(BrowserCommand::CloseTab {
            window_id: w,
            tab_id: TabId::new(31).unwrap(),
        })
        .unwrap();
    state.encode_session_v1(&b, p).unwrap()
}
fn roots(dir: &std::path::Path) -> AppRoots {
    AppRoots::resolve(PlatformRoots::Windows {
        local_app_data: Some(dir),
    })
    .unwrap()
}

#[test]
fn restores_the_exact_committed_bundle_into_a_different_live_opening() {
    let temp = tempfile::tempdir().unwrap();
    let r = roots(temp.path());
    let storage = owner(25);
    let data = payload(storage);
    let (mut state, b, p) = model(9, storage, &[1, 2]);
    let path = r.verified_profile_paths(&state, &b, p).unwrap();
    fs::create_dir_all(path.root()).unwrap();
    let mut db = WorkspaceSessionStore::create_new(path.root(), nz(25)).unwrap();
    let before = state.clone();
    assert_eq!(
        r.restore_workspace_session(&mut state, &b, p).unwrap(),
        None
    );
    assert_eq!(state, before);
    assert_eq!(db.commit_bundle(0, &catalog(), &data).unwrap(), 1);
    drop(db);
    assert_eq!(
        r.restore_workspace_session(&mut state, &b, p).unwrap(),
        Some(1)
    );
    assert_eq!(state.encode_session_v1(&b, p).unwrap(), data);
    assert_eq!(
        state.profile(p).unwrap().workspace_ids()[0],
        WorkspaceId::new(91).unwrap()
    );

    // A live target must not be overwritten, even from the very same revision.
    let warm = state.clone();
    assert!(matches!(
        r.restore_workspace_session(&mut state, &b, p),
        Err(WorkspaceRestoreError::Restore(_))
    ));
    assert_eq!(state, warm);
}

#[test]
fn opaque_catalog_payload_mismatch_or_corruption_never_reaches_the_reducer() {
    let temp = tempfile::tempdir().unwrap();
    let r = roots(temp.path());
    let storage = owner(25);
    let data = payload(storage);
    let (mut state, b, p) = model(9, storage, &[1, 2]);
    let unchanged = state.clone();
    let path = r.verified_profile_paths(&state, &b, p).unwrap();
    fs::create_dir_all(path.root()).unwrap();
    let mut db = WorkspaceSessionStore::create_new(path.root(), nz(25)).unwrap();
    let mut reversed = catalog();
    reversed.reverse();
    db.commit_bundle(0, &reversed, &data).unwrap();
    assert!(matches!(
        r.restore_workspace_session(&mut state, &b, p),
        Err(WorkspaceRestoreError::CatalogMismatch)
    ));
    assert_eq!(state, unchanged);
    db.commit_bundle(1, &catalog(), &payload(owner(26)))
        .unwrap();
    assert!(matches!(
        r.restore_workspace_session(&mut state, &b, p),
        Err(WorkspaceRestoreError::Payload(CodecError::WrongProfile))
    ));
    assert_eq!(state, unchanged);
    db.commit_bundle(2, &catalog(), b"not a session").unwrap();
    assert!(matches!(
        r.restore_workspace_session(&mut state, &b, p),
        Err(WorkspaceRestoreError::Payload(_))
    ));
    assert_eq!(state, unchanged);
    assert_eq!(
        WorkspaceSessionStore::read_existing(path.root(), nz(25))
            .unwrap()
            .snapshot()
            .unwrap()
            .revision(),
        3
    );
}

#[test]
fn stale_and_private_bindings_are_rejected_before_path_or_store_access() {
    let temp = tempfile::tempdir().unwrap();
    let r = roots(temp.path());
    let storage = owner(25);
    let (_, b, p) = model(9, storage, &[1, 2]);
    let (mut unrelated, fresh, _) = model(9, storage, &[1, 2]);
    let before = unrelated.clone();
    assert!(matches!(
        r.restore_workspace_session(&mut unrelated, &b, p),
        Err(WorkspaceRestoreError::Profile(_))
    ));
    assert_eq!(unrelated, before);
    let mut private = BrowserState::default();
    private
        .dispatch(BrowserCommand::CreatePrivateProfile {
            id: p,
            name: "Private".into(),
        })
        .unwrap();
    assert!(matches!(
        r.restore_workspace_session(&mut private, &b, p),
        Err(WorkspaceRestoreError::Profile(_))
    ));
    assert!(matches!(
        r.restore_workspace_session(&mut unrelated, &fresh, p),
        Err(WorkspaceRestoreError::Storage(_))
    ));
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn database_owner_and_current_workspace_keys_are_independently_verified() {
    let temp = tempfile::tempdir().unwrap();
    let r = roots(temp.path());
    let storage = owner(25);
    let (mut state, b, p) = model(9, storage, &[1, 3]);
    let before = state.clone();
    let path = r.verified_profile_paths(&state, &b, p).unwrap();
    fs::create_dir_all(path.root()).unwrap();
    let mut db = WorkspaceSessionStore::create_new(path.root(), nz(25)).unwrap();
    db.commit_bundle(0, &catalog(), &payload(storage)).unwrap();
    assert!(matches!(
        r.restore_workspace_session(&mut state, &b, p),
        Err(WorkspaceRestoreError::Restore(_))
    ));
    assert_eq!(state, before);
    let other = tempfile::tempdir().unwrap();
    let r = roots(other.path());
    let path = r.verified_profile_paths(&state, &b, p).unwrap();
    fs::create_dir_all(path.root()).unwrap();
    drop(WorkspaceSessionStore::create_new(path.root(), nz(26)).unwrap());
    assert!(matches!(
        r.restore_workspace_session(&mut state, &b, p),
        Err(WorkspaceRestoreError::Storage(_))
    ));
    assert_eq!(state, before);
}
