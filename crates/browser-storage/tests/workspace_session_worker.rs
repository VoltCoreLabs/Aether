use std::{
    num::NonZeroU128,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use browser_storage::{
    MAX_SESSION_PAYLOAD, SessionStore, SessionStoreError, WorkspaceCatalogEntry,
    WorkspaceSessionError, WorkspaceSessionStore, WorkspaceSessionWriter,
    WorkspaceSessionWriterError,
};

const OWNER: NonZeroU128 = NonZeroU128::new(1).unwrap();
const OTHER: NonZeroU128 = NonZeroU128::new(2).unwrap();

fn space(key: u128, name: &str) -> WorkspaceCatalogEntry {
    WorkspaceCatalogEntry {
        key: NonZeroU128::new(key).unwrap(),
        name: name.into(),
    }
}

fn poll(writer: &mut WorkspaceSessionWriter) -> Result<i64, WorkspaceSessionWriterError> {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(revision) = writer.try_take_commit()? {
            return Ok(revision);
        }
        assert!(Instant::now() < end, "missing workspace commit result");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn one_admitted_catalog_and_snapshot_are_owned_and_published_together() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = WorkspaceSessionWriter::create_new(root.path().into(), OWNER).unwrap();
    let mut catalog = vec![space(2, "Two"), space(1, "One")];
    let payload: Arc<[u8]> = Arc::from(b"synthetic A".as_slice());
    assert_eq!(writer.try_take_commit().unwrap(), None);
    writer
        .try_commit_bundle(0, &catalog, Arc::clone(&payload))
        .unwrap();
    catalog[0].name = "Edited after admission".into();
    assert!(matches!(
        writer.try_commit_bundle(1, &catalog, Arc::from([])),
        Err(WorkspaceSessionWriterError::CommitPending)
    ));
    assert_eq!(poll(&mut writer).unwrap(), 1);
    assert_eq!(Arc::strong_count(&payload), 1);
    let first = WorkspaceSessionStore::read_existing(root.path(), OWNER).unwrap();
    assert_eq!(first.catalog(), &[space(2, "Two"), space(1, "One")]);
    let snapshot = first.snapshot().unwrap();
    assert_eq!(
        (snapshot.revision(), snapshot.payload(), first.high_water()),
        (1, payload.as_ref(), 2)
    );

    writer
        .try_commit_bundle(0, &catalog, Arc::from(b"stale".as_slice()))
        .unwrap();
    assert!(matches!(
        poll(&mut writer),
        Err(WorkspaceSessionWriterError::Storage(
            WorkspaceSessionError::Storage(SessionStoreError::StaleRevision)
        ))
    ));
    assert_eq!(
        WorkspaceSessionStore::read_existing(root.path(), OWNER).unwrap(),
        first
    );
    writer
        .try_commit_bundle(1, &catalog, Arc::from(b"synthetic B".as_slice()))
        .unwrap();
    assert_eq!(writer.shutdown().unwrap(), Some(2));
    let second = WorkspaceSessionStore::read_existing(root.path(), OWNER).unwrap();
    assert_eq!(second.catalog(), catalog);
    assert_eq!(second.snapshot().unwrap().payload(), b"synthetic B");

    let reopened = WorkspaceSessionWriter::open_writer(root.path().into(), OWNER).unwrap();
    assert_eq!(reopened.shutdown().unwrap(), None);
}

#[test]
fn invalid_or_oversize_bundle_never_consumes_the_result_slot() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = WorkspaceSessionWriter::create_new(root.path().into(), OWNER).unwrap();
    let repeated = vec![space(1, "One"); 129];
    for catalog in [
        &repeated[..],
        &[space(1, &"x".repeat(4097))],
        &[space(1, "A"), space(1, "B")],
    ] {
        assert!(matches!(
            writer.try_commit_bundle(0, catalog, Arc::from([])),
            Err(WorkspaceSessionWriterError::Storage(
                WorkspaceSessionError::InvalidCatalog
            ))
        ));
    }
    assert!(matches!(
        writer.try_commit_bundle(0, &[], vec![0; MAX_SESSION_PAYLOAD + 1].into()),
        Err(WorkspaceSessionWriterError::Storage(
            WorkspaceSessionError::Storage(SessionStoreError::SnapshotTooLarge)
        ))
    ));
    let catalog = [space(1, "One")];
    writer
        .try_commit_bundle(0, &catalog, Arc::from([1]))
        .unwrap();
    drop(writer); // An unobserved, admitted commit still finishes and releases the lock.
    let saved = WorkspaceSessionStore::read_existing(root.path(), OWNER).unwrap();
    assert_eq!(
        (saved.catalog(), saved.snapshot().unwrap().revision()),
        (catalog.as_slice(), 1)
    );
}

#[test]
fn opening_is_explicit_and_never_uses_another_store_or_schema() {
    let root = tempfile::tempdir().unwrap();
    assert!(WorkspaceSessionWriter::open_writer(root.path().into(), OWNER).is_err());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    let existing = SessionStore::create_new(root.path(), OWNER).unwrap();
    drop(existing);
    assert!(WorkspaceSessionWriter::open_writer(root.path().into(), OWNER).is_err());
    assert!(SessionStore::open_writer(root.path(), OWNER).is_ok());

    let v2 = tempfile::tempdir().unwrap();
    let writer = WorkspaceSessionWriter::create_new(v2.path().into(), OWNER).unwrap();
    assert!(matches!(
        WorkspaceSessionWriter::open_writer(v2.path().into(), OWNER),
        Err(WorkspaceSessionWriterError::Storage(
            WorkspaceSessionError::Storage(SessionStoreError::ProfileBusy)
        ))
    ));
    assert_eq!(writer.shutdown().unwrap(), None);
    assert!(WorkspaceSessionWriter::open_writer(v2.path().into(), OTHER).is_err());
    assert!(WorkspaceSessionWriter::open_writer(v2.path().into(), OWNER).is_ok());
}

#[test]
fn busy_transaction_returns_one_error_without_splitting_or_retrying_the_bundle() {
    let root = tempfile::tempdir().unwrap();
    let mut writer = WorkspaceSessionWriter::create_new(root.path().into(), OWNER).unwrap();
    writer
        .try_commit_bundle(0, &[space(1, "Before")], Arc::from(b"before".as_slice()))
        .unwrap();
    assert_eq!(poll(&mut writer).unwrap(), 1);
    let first = WorkspaceSessionStore::read_existing(root.path(), OWNER).unwrap();

    let mut other = rusqlite::Connection::open(root.path().join("browser.sqlite")).unwrap();
    let lock = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let changed = [space(1, "After"), space(2, "New")];
    writer
        .try_commit_bundle(1, &changed, Arc::from(b"after".as_slice()))
        .unwrap();
    assert!(matches!(
        poll(&mut writer),
        Err(WorkspaceSessionWriterError::Storage(
            WorkspaceSessionError::Storage(SessionStoreError::DatabaseBusy)
        ))
    ));
    assert_eq!(writer.try_take_commit().unwrap(), None);
    drop(lock);
    assert_eq!(
        WorkspaceSessionStore::read_existing(root.path(), OWNER).unwrap(),
        first
    );
    writer
        .try_commit_bundle(1, &changed, Arc::from(b"after".as_slice()))
        .unwrap();
    assert_eq!(writer.shutdown().unwrap(), Some(2));
    let after = WorkspaceSessionStore::read_existing(root.path(), OWNER).unwrap();
    assert_eq!(
        (
            after.catalog(),
            after.high_water(),
            after.snapshot().unwrap().payload()
        ),
        (changed.as_slice(), 2, b"after".as_slice())
    );
}
