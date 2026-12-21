use std::{
    num::NonZeroU128,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use browser_storage::{
    MAX_SESSION_PAYLOAD, SessionStore, SessionStoreError, SessionWriter, SessionWriterError,
};

const OWNER: NonZeroU128 = NonZeroU128::new(1).unwrap();
const OTHER: NonZeroU128 = NonZeroU128::new(2).unwrap();

fn wait_for_commit(writer: &mut SessionWriter) -> Result<i64, SessionWriterError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(revision) = writer.try_take_commit()? {
            return Ok(revision);
        }
        assert!(
            Instant::now() < deadline,
            "session commit result did not arrive"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn one_outstanding_commit_until_observed_and_cas_result_is_exact() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = SessionWriter::create_new(root.path().to_owned(), OWNER).unwrap();
    assert_eq!(writer.try_take_commit().unwrap(), None);

    let payload: Arc<[u8]> = Arc::from(b"complete A".as_slice());
    writer.try_commit(0, Arc::clone(&payload)).unwrap();
    assert!(matches!(
        writer.try_commit(1, Arc::from(b"not admitted".as_slice())),
        Err(SessionWriterError::CommitPending)
    ));
    assert_eq!(wait_for_commit(&mut writer).unwrap(), 1);
    assert_eq!(Arc::strong_count(&payload), 1);
    assert_eq!(writer.try_take_commit().unwrap(), None);

    writer
        .try_commit(0, Arc::from(b"stale".as_slice()))
        .unwrap();
    assert!(matches!(
        wait_for_commit(&mut writer),
        Err(SessionWriterError::Storage(
            SessionStoreError::StaleRevision
        ))
    ));
    let a = SessionStore::read_existing(root.path(), OWNER)
        .unwrap()
        .unwrap();
    assert_eq!((a.revision(), a.payload()), (1, b"complete A".as_slice()));

    writer
        .try_commit(1, Arc::from(b"complete B".as_slice()))
        .unwrap();
    assert_eq!(writer.shutdown().unwrap(), Some(2));
    let b = SessionStore::read_existing(root.path(), OWNER)
        .unwrap()
        .unwrap();
    assert_eq!((b.revision(), b.payload()), (2, b"complete B".as_slice()));
}

#[test]
fn joins_and_releases_the_single_profile_lock_even_with_unobserved_work() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = SessionWriter::create_new(root.path().to_owned(), OWNER).unwrap();
    assert!(matches!(
        SessionWriter::open_writer(root.path().to_owned(), OWNER),
        Err(SessionWriterError::Storage(SessionStoreError::ProfileBusy))
    ));
    writer
        .try_commit(0, Arc::from(b"complete A".as_slice()))
        .unwrap();
    drop(writer);

    let a = SessionStore::read_existing(root.path(), OWNER)
        .unwrap()
        .unwrap();
    assert_eq!((a.revision(), a.payload()), (1, b"complete A".as_slice()));
    let mut sequential = SessionWriter::open_writer(root.path().to_owned(), OWNER).unwrap();
    sequential
        .try_commit(0, Arc::from(b"stale".as_slice()))
        .unwrap();
    assert!(matches!(
        sequential.shutdown(),
        Err(SessionWriterError::Storage(
            SessionStoreError::StaleRevision
        ))
    ));
    assert_eq!(
        SessionWriter::open_writer(root.path().to_owned(), OWNER)
            .unwrap()
            .shutdown()
            .unwrap(),
        None
    );
}

#[test]
fn rejects_oversize_before_admission_without_displacing_a_valid_commit() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = SessionWriter::create_new(root.path().to_owned(), OWNER).unwrap();
    assert!(matches!(
        writer.try_commit(0, vec![0; MAX_SESSION_PAYLOAD + 1].into()),
        Err(SessionWriterError::Storage(
            SessionStoreError::SnapshotTooLarge
        ))
    ));
    assert_eq!(writer.try_take_commit().unwrap(), None);
    assert_eq!(
        SessionStore::read_existing(root.path(), OWNER).unwrap(),
        None
    );

    let payload: Arc<[u8]> = vec![7; MAX_SESSION_PAYLOAD].into();
    writer.try_commit(0, Arc::clone(&payload)).unwrap();
    assert_eq!(writer.shutdown().unwrap(), Some(1));
    assert_eq!(
        SessionStore::read_existing(root.path(), OWNER)
            .unwrap()
            .unwrap()
            .payload(),
        &*payload
    );
}

#[test]
fn startup_keeps_existing_storage_scope_and_never_implicitly_creates() {
    let root = tempfile::tempdir().unwrap();
    assert!(matches!(
        SessionWriter::open_writer(root.path().to_owned(), OWNER),
        Err(SessionWriterError::Storage(SessionStoreError::Missing))
    ));
    assert_eq!(root.path().read_dir().unwrap().count(), 0);

    let mut writer = SessionWriter::create_new(root.path().to_owned(), OWNER).unwrap();
    writer
        .try_commit(0, Arc::from(b"owned".as_slice()))
        .unwrap();
    assert_eq!(writer.shutdown().unwrap(), Some(1));
    assert!(matches!(
        SessionWriter::open_writer(root.path().to_owned(), OTHER),
        Err(SessionWriterError::Storage(
            SessionStoreError::ProfileMismatch
        ))
    ));
    assert!(matches!(
        SessionWriter::create_new(root.path().to_owned(), OTHER),
        Err(SessionWriterError::Storage(
            SessionStoreError::AlreadyExists
        ))
    ));

    let other = tempfile::tempdir().unwrap();
    let mut writer = SessionWriter::create_new(other.path().to_owned(), OTHER).unwrap();
    writer
        .try_commit(0, Arc::from(b"independent".as_slice()))
        .unwrap();
    assert_eq!(writer.shutdown().unwrap(), Some(1));
    assert_eq!(
        SessionStore::read_existing(root.path(), OWNER)
            .unwrap()
            .unwrap()
            .payload(),
        b"owned"
    );
}

#[test]
fn sqlite_busy_is_returned_without_retrying_or_displacing_the_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = SessionWriter::create_new(root.path().to_owned(), OWNER).unwrap();
    writer
        .try_commit(0, Arc::from(b"complete A".as_slice()))
        .unwrap();
    assert_eq!(wait_for_commit(&mut writer).unwrap(), 1);
    let a = SessionStore::read_existing(root.path(), OWNER).unwrap();

    let mut other = rusqlite::Connection::open(root.path().join("browser.sqlite")).unwrap();
    let transaction = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    writer
        .try_commit(1, Arc::from(b"attempt B".as_slice()))
        .unwrap();
    assert!(matches!(
        wait_for_commit(&mut writer),
        Err(SessionWriterError::Storage(SessionStoreError::DatabaseBusy))
    ));
    assert_eq!(SessionStore::read_existing(root.path(), OWNER).unwrap(), a);
    drop(transaction);
    drop(other);

    writer
        .try_commit(1, Arc::from(b"complete B".as_slice()))
        .unwrap();
    assert_eq!(writer.shutdown().unwrap(), Some(2));
}
