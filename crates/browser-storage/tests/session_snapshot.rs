use std::{fs, num::NonZeroU128, path::Path};

use browser_storage::{MAX_SESSION_PAYLOAD, SessionStore, SessionStoreError};
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

const OWNER: NonZeroU128 = NonZeroU128::new(41).unwrap();
const OTHER: NonZeroU128 = NonZeroU128::new(42).unwrap();

fn read(root: &Path, owner: NonZeroU128) -> (i64, Vec<u8>) {
    let snapshot = SessionStore::read_existing(root, owner).unwrap().unwrap();
    (snapshot.revision(), snapshot.payload().to_vec())
}

fn raw(root: &Path) -> Connection {
    Connection::open_with_flags(
        root.join("browser.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )
    .unwrap()
}

#[test]
fn creates_an_owned_empty_store_then_commits_and_reopens_complete_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(matches!(
        SessionStore::read_existing(root, OWNER),
        Err(SessionStoreError::Missing)
    ));
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);

    let mut store = SessionStore::create_new(root, OWNER).unwrap();
    assert!(SessionStore::read_existing(root, OWNER).unwrap().is_none());
    assert_eq!(store.commit_latest(0, b"A\0old").unwrap(), 1);
    assert_eq!(read(root, OWNER), (1, b"A\0old".to_vec()));
    drop(store);

    let mut store = SessionStore::open_writer(root, OWNER).unwrap();
    assert_eq!(store.commit_latest(1, b"B\0new").unwrap(), 2);
    drop(store);
    assert_eq!(read(root, OWNER), (2, b"B\0new".to_vec()));
}

#[test]
fn profile_lock_and_sqlite_busy_are_distinct_and_do_not_replace_a() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut store = SessionStore::create_new(root, OWNER).unwrap();
    store.commit_latest(0, b"A").unwrap();
    assert!(matches!(
        SessionStore::open_writer(root, OWNER),
        Err(SessionStoreError::ProfileBusy)
    ));
    let mut connection = raw(root);
    let blocker = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    assert!(matches!(
        store.commit_latest(1, b"B"),
        Err(SessionStoreError::DatabaseBusy)
    ));
    assert_eq!(read(root, OWNER), (1, b"A".to_vec()));
    blocker.rollback().unwrap();
    drop(connection);
    assert_eq!(store.commit_latest(1, b"B").unwrap(), 2);
    assert_eq!(read(root, OWNER), (2, b"B".to_vec()));
}

#[test]
fn wrong_uuid_future_schema_and_no_clobber_paths_leave_the_database_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("browser.sqlite");
    let mut store = SessionStore::create_new(root, OWNER).unwrap();
    store.commit_latest(0, b"A").unwrap();
    drop(store);
    let original = fs::read(&path).unwrap();

    assert!(matches!(
        SessionStore::create_new(root, OWNER),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert!(matches!(
        SessionStore::read_existing(root, OTHER),
        Err(SessionStoreError::ProfileMismatch)
    ));
    assert!(matches!(
        SessionStore::open_writer(root, OTHER),
        Err(SessionStoreError::ProfileMismatch)
    ));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(read(root, OWNER), (1, b"A".to_vec()));

    raw(root).pragma_update(None, "user_version", 2).unwrap();
    let future = fs::read(&path).unwrap();
    assert!(matches!(
        SessionStore::read_existing(root, OWNER),
        Err(SessionStoreError::UnsupportedSchema)
    ));
    assert!(matches!(
        SessionStore::open_writer(root, OWNER),
        Err(SessionStoreError::UnsupportedSchema)
    ));
    assert_eq!(fs::read(&path).unwrap(), future);
}

#[test]
fn never_initializes_an_unrelated_sqlite_database_or_even_an_existing_empty_file() {
    let foreign = tempfile::tempdir().unwrap();
    let root = foreign.path();
    let path = root.join("browser.sqlite");
    Connection::open(&path)
        .unwrap()
        .execute_batch("CREATE TABLE other (n INTEGER); INSERT INTO other VALUES (55);")
        .unwrap();
    let original = fs::read(&path).unwrap();
    assert!(matches!(
        SessionStore::read_existing(root, OWNER),
        Err(SessionStoreError::ForeignDatabase)
    ));
    assert!(matches!(
        SessionStore::open_writer(root, OWNER),
        Err(SessionStoreError::ForeignDatabase)
    ));
    assert!(matches!(
        SessionStore::create_new(root, OWNER),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert_eq!(fs::read(&path).unwrap(), original);

    let empty = tempfile::tempdir().unwrap();
    let path = empty.path().join("browser.sqlite");
    fs::write(&path, []).unwrap();
    assert!(matches!(
        SessionStore::open_writer(empty.path(), OWNER),
        Err(SessionStoreError::ForeignDatabase)
    ));
    assert!(matches!(
        SessionStore::create_new(empty.path(), OWNER),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert!(fs::read(&path).unwrap().is_empty());
}

#[test]
fn oversize_revision_exhaustion_and_malformed_envelopes_do_not_publish_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut store = SessionStore::create_new(root, OWNER).unwrap();
    store.commit_latest(0, b"A").unwrap();
    assert!(matches!(
        store.commit_latest(1, &vec![0; MAX_SESSION_PAYLOAD + 1]),
        Err(SessionStoreError::SnapshotTooLarge)
    ));
    assert_eq!(read(root, OWNER), (1, b"A".to_vec()));
    drop(store);

    let connection = raw(root);
    connection
        .execute("UPDATE session_snapshot SET revision = ?1", [i64::MAX])
        .unwrap();
    drop(connection);
    let mut store = SessionStore::open_writer(root, OWNER).unwrap();
    assert!(matches!(
        store.commit_latest(i64::MAX, b"B"),
        Err(SessionStoreError::RevisionExhausted)
    ));
    assert_eq!(read(root, OWNER), (i64::MAX, b"A".to_vec()));
    drop(store);

    let connection = raw(root);
    connection
        .execute("UPDATE session_snapshot SET payload_format = 2", [])
        .unwrap();
    drop(connection);
    let unknown = fs::read(root.join("browser.sqlite")).unwrap();
    assert!(matches!(
        SessionStore::read_existing(root, OWNER),
        Err(SessionStoreError::UnsupportedPayload)
    ));
    assert!(matches!(
        SessionStore::open_writer(root, OWNER),
        Err(SessionStoreError::UnsupportedPayload)
    ));
    assert_eq!(fs::read(root.join("browser.sqlite")).unwrap(), unknown);

    let connection = raw(root);
    connection
        .execute("DELETE FROM session_snapshot", [])
        .unwrap();
    drop(connection);
    assert!(matches!(
        SessionStore::read_existing(root, OWNER),
        Err(SessionStoreError::MalformedDatabase)
    ));
}

#[test]
fn rejects_an_invalid_sidecar_before_creating_or_opening_a_database() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("browser.sqlite-journal")).unwrap();
    assert!(matches!(
        SessionStore::create_new(root, OWNER),
        Err(SessionStoreError::UntrustedPath)
    ));
    assert!(!root.join("browser.sqlite").exists());
    assert!(!root.join(".aether-writer.lock").exists());
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_directory_and_sidecar_inside_owned_fixtures() {
    use std::os::unix::fs::symlink;

    let left = tempfile::tempdir().unwrap();
    let right = tempfile::tempdir().unwrap();
    let alias = left.path().join("profile");
    symlink(right.path(), &alias).unwrap();
    assert!(matches!(
        SessionStore::create_new(&alias, OWNER),
        Err(SessionStoreError::UntrustedPath)
    ));
    assert_eq!(fs::read_dir(right.path()).unwrap().count(), 0);

    let target = right.path().join("fixture");
    fs::write(&target, b"unchanged").unwrap();
    symlink(&target, left.path().join("browser.sqlite-wal")).unwrap();
    assert!(matches!(
        SessionStore::create_new(left.path(), OWNER),
        Err(SessionStoreError::UntrustedPath)
    ));
    assert_eq!(fs::read(target).unwrap(), b"unchanged");
    assert!(!left.path().join("browser.sqlite").exists());
}

#[test]
fn existing_non_wal_store_is_refused_without_reconfiguring_or_mutating_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = root.join("browser.sqlite");
    let mut store = SessionStore::create_new(root, OWNER).unwrap();
    store.commit_latest(0, b"A\0unchanged").unwrap();
    drop(store);

    let connection = raw(root);
    let mode: String = connection
        .query_row("PRAGMA journal_mode=DELETE", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    drop(connection);
    let a = fs::read(&path).unwrap();

    assert!(matches!(
        SessionStore::read_existing(root, OWNER),
        Err(SessionStoreError::UnsupportedJournal)
    ));
    assert!(matches!(
        SessionStore::open_writer(root, OWNER),
        Err(SessionStoreError::UnsupportedJournal)
    ));
    assert_eq!(fs::read(&path).unwrap(), a);
    let connection = raw(root);
    let mode: String = connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    let application: i64 = connection
        .pragma_query_value(None, "application_id", |row| row.get(0))
        .unwrap();
    let schema: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(
        (mode.as_str(), application, schema),
        ("delete", 0x4145_5448, 1)
    );
    let row: (i64, i64, Vec<u8>) = connection
        .query_row(
            "SELECT revision, payload_format, payload FROM session_snapshot WHERE singleton = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(row, (1, 1, b"A\0unchanged".to_vec()));
}

#[test]
fn expected_revision_rejects_a_stale_save_including_one_meant_for_an_empty_store() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut store = SessionStore::create_new(root, OWNER).unwrap();
    assert!(matches!(
        store.commit_latest(1, b"not the first snapshot"),
        Err(SessionStoreError::StaleRevision)
    ));
    assert!(SessionStore::read_existing(root, OWNER).unwrap().is_none());

    assert_eq!(store.commit_latest(0, b"A\0first").unwrap(), 1);
    assert_eq!(store.commit_latest(1, b"B\0newest").unwrap(), 2);
    for expected in [0, 1, 3] {
        assert!(matches!(
            store.commit_latest(expected, b"stale attempt"),
            Err(SessionStoreError::StaleRevision)
        ));
        assert_eq!(read(root, OWNER), (2, b"B\0newest".to_vec()));
    }
    drop(store);
    assert_eq!(read(root, OWNER), (2, b"B\0newest".to_vec()));
    let mut writer = SessionStore::open_writer(root, OWNER).unwrap();
    assert_eq!(writer.commit_latest(2, b"C\0current").unwrap(), 3);
    assert_eq!(read(root, OWNER), (3, b"C\0current".to_vec()));
}
