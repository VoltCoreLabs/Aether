use std::{fs, num::NonZeroU128};

use browser_storage::{
    SessionStore, SessionStoreError, WorkspaceCatalogEntry, WorkspaceSessionError,
    WorkspaceSessionStore,
};
use rusqlite::{Connection, TransactionBehavior};

const OWNER: NonZeroU128 = NonZeroU128::new(1).unwrap();
const OTHER: NonZeroU128 = NonZeroU128::new(2).unwrap();

fn space(key: u128, name: &str) -> WorkspaceCatalogEntry {
    WorkspaceCatalogEntry {
        key: NonZeroU128::new(key).unwrap(),
        name: name.into(),
    }
}

#[test]
fn legacy_and_fresh_catalog_schema_refuse_each_other_without_migration() {
    for populated in [false, true] {
        let v1 = tempfile::tempdir().unwrap();
        let mut writer = SessionStore::create_new(v1.path(), OWNER).unwrap();
        if populated {
            writer.commit_latest(0, b"legacy").unwrap();
        }
        drop(writer);
        let before = fs::read(v1.path().join("browser.sqlite")).unwrap();

        assert!(matches!(
            WorkspaceSessionStore::read_existing(v1.path(), OWNER),
            Err(WorkspaceSessionError::Storage(
                SessionStoreError::UnsupportedSchema
            ))
        ));
        assert!(matches!(
            WorkspaceSessionStore::open_writer(v1.path(), OWNER),
            Err(WorkspaceSessionError::Storage(
                SessionStoreError::UnsupportedSchema
            ))
        ));
        assert!(matches!(
            WorkspaceSessionStore::create_new(v1.path(), OWNER),
            Err(WorkspaceSessionError::Storage(
                SessionStoreError::AlreadyExists
            ))
        ));
        assert_eq!(fs::read(v1.path().join("browser.sqlite")).unwrap(), before);
        let legacy = SessionStore::read_existing(v1.path(), OWNER).unwrap();
        assert_eq!(
            legacy.as_ref().map(|saved| saved.payload()),
            populated.then_some(b"legacy".as_slice())
        );
    }

    let v2 = tempfile::tempdir().unwrap();
    assert!(matches!(
        WorkspaceSessionStore::read_existing(v2.path(), OWNER),
        Err(WorkspaceSessionError::Storage(SessionStoreError::Missing))
    ));
    assert!(matches!(
        WorkspaceSessionStore::open_writer(v2.path(), OWNER),
        Err(WorkspaceSessionError::Storage(SessionStoreError::Missing))
    ));
    assert_eq!(v2.path().read_dir().unwrap().count(), 0);
    drop(WorkspaceSessionStore::create_new(v2.path(), OWNER).unwrap());
    let before = fs::read(v2.path().join("browser.sqlite")).unwrap();
    assert!(matches!(
        SessionStore::read_existing(v2.path(), OWNER),
        Err(SessionStoreError::UnsupportedSchema)
    ));
    assert!(matches!(
        SessionStore::open_writer(v2.path(), OWNER),
        Err(SessionStoreError::UnsupportedSchema)
    ));
    assert!(matches!(
        WorkspaceSessionStore::create_new(v2.path(), OTHER),
        Err(WorkspaceSessionError::Storage(
            SessionStoreError::AlreadyExists
        ))
    ));
    assert_eq!(fs::read(v2.path().join("browser.sqlite")).unwrap(), before);
    let empty = WorkspaceSessionStore::read_existing(v2.path(), OWNER).unwrap();
    assert!(empty.catalog().is_empty());
    assert_eq!(empty.high_water(), 0);
    assert!(empty.snapshot().is_none());
}

#[test]
fn coherent_reopen_preserves_the_order_names_and_opaque_payload() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
    let first = [space(1, "Work"), space(2, "Home")];
    let renamed = [space(2, "Renamed"), space(1, "Work")];
    assert_eq!(store.commit_bundle(0, &first, b"V1 A").unwrap(), 1);
    let a = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
    assert!(matches!(
        store.commit_bundle(0, &renamed, b"stale"),
        Err(WorkspaceSessionError::Storage(
            SessionStoreError::StaleRevision
        ))
    ));
    assert_eq!(
        WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
        a
    );
    drop(store);

    let mut store = WorkspaceSessionStore::open_writer(dir.path(), OWNER).unwrap();
    assert_eq!(store.commit_bundle(1, &renamed, b"V1 B").unwrap(), 2);
    drop(store);
    let b = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
    assert_eq!(b.catalog(), renamed);
    assert_eq!(b.high_water(), 2);
    let snapshot = b.snapshot().unwrap();
    assert_eq!(
        (snapshot.revision(), snapshot.payload()),
        (2, b"V1 B".as_slice())
    );
    assert_eq!(a.catalog(), first);
    assert_eq!(a.snapshot().unwrap().payload(), b"V1 A");
}

#[test]
fn deleting_a_workspace_retires_its_key_and_invalid_updates_are_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
    assert_eq!(
        store
            .commit_bundle(0, &[space(2, "Two"), space(1, "One")], b"A")
            .unwrap(),
        1
    );
    assert_eq!(store.commit_bundle(1, &[], b"empty catalog").unwrap(), 2);
    let before = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
    assert_eq!(before.high_water(), 2);
    assert!(matches!(
        store.commit_bundle(2, &[space(1, "Retired")], b"old key"),
        Err(WorkspaceSessionError::RetiredKey)
    ));
    assert!(matches!(
        store.commit_bundle(2, &[space(4, "Gap")], b"gap"),
        Err(WorkspaceSessionError::NonSequentialKey)
    ));
    assert!(matches!(
        store.commit_bundle(
            2,
            &[space(3, "Duplicate"), space(3, "Duplicate")],
            b"duplicate"
        ),
        Err(WorkspaceSessionError::InvalidCatalog)
    ));
    assert!(matches!(
        store.commit_bundle(2, &[space(3, "Untrimmed ")], b"invalid name"),
        Err(WorkspaceSessionError::InvalidCatalog)
    ));
    assert_eq!(
        WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
        before
    );
    assert_eq!(
        store.commit_bundle(2, &[space(3, "New")], b"next").unwrap(),
        3
    );
    assert_eq!(
        WorkspaceSessionStore::read_existing(dir.path(), OWNER)
            .unwrap()
            .high_water(),
        3
    );
}

#[test]
fn sole_writer_lock_busy_and_wrong_owner_never_change_a_committed_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
    let catalog = [space(1, "One")];
    store.commit_bundle(0, &catalog, b"A").unwrap();
    let before = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
    assert!(matches!(
        WorkspaceSessionStore::open_writer(dir.path(), OWNER),
        Err(WorkspaceSessionError::Storage(
            SessionStoreError::ProfileBusy
        ))
    ));
    assert!(matches!(
        WorkspaceSessionStore::read_existing(dir.path(), OTHER),
        Err(WorkspaceSessionError::Storage(
            SessionStoreError::ProfileMismatch
        ))
    ));
    let mut raw = Connection::open(dir.path().join("browser.sqlite")).unwrap();
    let blocked = raw
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    assert!(matches!(
        store.commit_bundle(1, &catalog, b"busy"),
        Err(WorkspaceSessionError::Storage(
            SessionStoreError::DatabaseBusy
        ))
    ));
    blocked.rollback().unwrap();
    drop(store);

    assert!(matches!(
        WorkspaceSessionStore::open_writer(dir.path(), OTHER),
        Err(WorkspaceSessionError::Storage(
            SessionStoreError::ProfileMismatch
        ))
    ));
    assert_eq!(
        WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
        before
    );
    assert!(WorkspaceSessionStore::open_writer(dir.path(), OWNER).is_ok());
}

#[test]
fn existing_non_wal_future_version_and_noncontiguous_catalog_fail_closed() {
    for case in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("browser.sqlite");
        let mut writer = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
        writer
            .commit_bundle(0, &[space(1, "One")], b"owned")
            .unwrap();
        drop(writer);

        let sqlite = Connection::open(&db).unwrap();
        match case {
            0 => {
                let mode: String = sqlite
                    .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
                    .unwrap();
                assert_eq!(mode, "delete");
            }
            1 => sqlite.pragma_update(None, "user_version", 3).unwrap(),
            _ => {
                sqlite
                    .execute("UPDATE workspace_catalog SET ordinal = 1", [])
                    .unwrap();
            }
        }
        drop(sqlite);
        let before = fs::read(&db).unwrap();
        let expected = |error| {
            matches!(
                (case, error),
                (
                    0,
                    WorkspaceSessionError::Storage(SessionStoreError::UnsupportedJournal)
                ) | (
                    1,
                    WorkspaceSessionError::Storage(SessionStoreError::UnsupportedSchema)
                ) | (2, WorkspaceSessionError::InvalidCatalog)
            )
        };

        assert!(expected(
            WorkspaceSessionStore::read_existing(dir.path(), OWNER)
                .err()
                .unwrap()
        ));
        assert!(expected(
            WorkspaceSessionStore::open_writer(dir.path(), OWNER)
                .err()
                .unwrap()
        ));
        assert_eq!(fs::read(&db).unwrap(), before);
    }
}

#[test]
fn ordinary_schema_object_changes_are_refused_in_both_versions() {
    for version_two in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = root.join("browser.sqlite");
        let alter = if version_two {
            drop(WorkspaceSessionStore::create_new(root, OWNER).unwrap());
            "ALTER TABLE workspace_catalog ADD COLUMN note TEXT"
        } else {
            drop(SessionStore::create_new(root, OWNER).unwrap());
            "ALTER TABLE session_snapshot ADD COLUMN note TEXT"
        };
        Connection::open(&db).unwrap().execute(alter, []).unwrap();
        let before = fs::read(&db).unwrap();

        if version_two {
            assert!(matches!(
                WorkspaceSessionStore::read_existing(root, OWNER),
                Err(WorkspaceSessionError::Storage(
                    SessionStoreError::MalformedDatabase
                ))
            ));
            assert!(matches!(
                WorkspaceSessionStore::open_writer(root, OWNER),
                Err(WorkspaceSessionError::Storage(
                    SessionStoreError::MalformedDatabase
                ))
            ));
        } else {
            assert!(matches!(
                SessionStore::read_existing(root, OWNER),
                Err(SessionStoreError::MalformedDatabase)
            ));
            assert!(matches!(
                SessionStore::open_writer(root, OWNER),
                Err(SessionStoreError::MalformedDatabase)
            ));
        }
        assert_eq!(fs::read(&db).unwrap(), before);
    }
}
