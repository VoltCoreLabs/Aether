use std::{fs, num::NonZeroU128};

use browser_storage::{SessionStore, SessionStoreError};
use rusqlite::Connection;
use tempfile::tempdir;

const OWNER: NonZeroU128 = NonZeroU128::new(1).unwrap();
const OTHER: NonZeroU128 = NonZeroU128::new(2).unwrap();

#[test]
fn live_wal_backup_reopens_at_the_exact_revision_and_writes_diverge() {
    let source = tempdir().unwrap();
    let destination = tempdir().unwrap();
    let mut original = SessionStore::create_new(source.path(), OWNER).unwrap();
    // Pin an older snapshot, so the latest commit cannot be checkpointed away.
    let reader = Connection::open(source.path().join("browser.sqlite")).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let old: i64 = reader
        .query_row("SELECT revision FROM session_snapshot", [], |r| r.get(0))
        .unwrap();
    assert_eq!(old, 0);
    original.commit_latest(0, b"one").unwrap();
    let expected = vec![0x4b; 96 * 1024];
    original.commit_latest(1, &expected).unwrap();
    assert!(
        fs::metadata(source.path().join("browser.sqlite-wal"))
            .unwrap()
            .len()
            > 32
    );

    original.backup_v1(destination.path(), 2).unwrap();
    assert!(matches!(
        SessionStore::read_existing(destination.path(), OTHER),
        Err(SessionStoreError::ProfileMismatch)
    ));
    let copy = SessionStore::read_existing(destination.path(), OWNER)
        .unwrap()
        .unwrap();
    assert_eq!(copy.revision(), 2);
    assert_eq!(copy.payload(), expected);
    let mut independent = SessionStore::open_writer(destination.path(), OWNER).unwrap();
    assert_eq!(original.commit_latest(2, b"source only").unwrap(), 3);
    assert_eq!(independent.commit_latest(2, b"backup only").unwrap(), 3);
    drop((reader, original, independent));
    for (root, bytes) in [
        (source.path(), b"source only".as_slice()),
        (destination.path(), b"backup only".as_slice()),
    ] {
        let saved = SessionStore::read_existing(root, OWNER).unwrap().unwrap();
        assert_eq!((saved.revision(), saved.payload()), (3, bytes));
    }
}

#[test]
fn empty_store_and_refusals_do_not_replace_or_create_an_output() {
    let source = tempdir().unwrap();
    let destination = tempdir().unwrap();
    let mut original = SessionStore::create_new(source.path(), OWNER).unwrap();
    assert!(matches!(
        original.backup_v1(destination.path(), 4),
        Err(SessionStoreError::StaleRevision)
    ));
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 0);

    let sidecar = destination.path().join("browser.sqlite-wal");
    fs::write(&sidecar, b"unrelated").unwrap();
    assert!(matches!(
        original.backup_v1(destination.path(), 0),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert_eq!(fs::read(&sidecar).unwrap(), b"unrelated");
    assert!(!destination.path().join("browser.sqlite").exists());
    fs::remove_file(sidecar).unwrap();

    original.backup_v1(destination.path(), 0).unwrap();
    assert!(
        SessionStore::read_existing(destination.path(), OWNER)
            .unwrap()
            .is_none()
    );
    original.commit_latest(0, b"later").unwrap();
    assert!(matches!(
        original.backup_v1(destination.path(), 1),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert!(
        SessionStore::read_existing(destination.path(), OWNER)
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        original.backup_v1(source.path(), 1),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert_eq!(
        SessionStore::read_existing(source.path(), OWNER)
            .unwrap()
            .unwrap()
            .payload(),
        b"later"
    );
}

#[test]
fn occupied_or_untrusted_destination_does_not_change_foreign_bytes() {
    let source = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let mut original = SessionStore::create_new(source.path(), OWNER).unwrap();
    let mut foreign = SessionStore::create_new(dest.path(), OTHER).unwrap();
    foreign.commit_latest(0, b"foreign").unwrap();
    assert!(matches!(
        original.backup_v1(dest.path(), 0),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert!(matches!(
        original.backup_v1(&dest.path().join("..").join("ignored"), 0),
        Err(SessionStoreError::UntrustedPath)
    ));
    assert_eq!(
        SessionStore::read_existing(dest.path(), OTHER)
            .unwrap()
            .unwrap()
            .payload(),
        b"foreign"
    );
}

#[cfg(unix)]
#[test]
fn symlinked_destination_parent_is_rejected_without_writing_through_it() {
    let source = tempdir().unwrap();
    let outer = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let alias = outer.path().join("alias");
    std::os::unix::fs::symlink(dest.path(), &alias).unwrap();
    let mut original = SessionStore::create_new(source.path(), OWNER).unwrap();
    assert!(matches!(
        original.backup_v1(&alias, 0),
        Err(SessionStoreError::UntrustedPath)
    ));
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
}

#[test]
fn racing_backups_publish_exactly_one_complete_database_and_clean_their_staging() {
    use std::{
        sync::{Arc, Barrier},
        thread,
    };

    let destination = tempdir().unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let results = thread::scope(|scope| {
        let start = |owner: NonZeroU128, value: u8| {
            let barrier = Arc::clone(&barrier);
            let dir = destination.path();
            scope.spawn(move || {
                let source = tempdir().unwrap();
                let mut store = SessionStore::create_new(source.path(), owner).unwrap();
                store.commit_latest(0, &vec![value; 256 * 1024]).unwrap();
                barrier.wait();
                match store.backup_v1(dir, 1) {
                    Ok(()) => Some((owner, value)),
                    Err(SessionStoreError::AlreadyExists) => None,
                    Err(other) => panic!("unexpected backup result: {other}"),
                }
            })
        };
        let a = start(OWNER, 0x31);
        let b = start(OTHER, 0x47);
        [a.join().unwrap(), b.join().unwrap()]
    });
    let winners: Vec<_> = results.into_iter().flatten().collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 1);
    let (owner, value) = winners[0];
    let row = SessionStore::read_existing(destination.path(), owner)
        .unwrap()
        .unwrap();
    assert_eq!((row.revision(), row.payload().len()), (1, 256 * 1024));
    assert!(row.payload().iter().all(|&b| b == value));
}

#[test]
fn existing_writer_lock_marks_an_occupied_backup_destination() {
    let source = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let _claimed = browser_storage::ProfileWriteGuard::try_acquire(dest.path()).unwrap();
    let mut store = SessionStore::create_new(source.path(), OWNER).unwrap();
    assert!(matches!(
        store.backup_v1(dest.path(), 0),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 1);
    assert!(!dest.path().join("browser.sqlite").exists());
}
