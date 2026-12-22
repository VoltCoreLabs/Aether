use std::{fs, num::NonZeroU128};

use browser_storage::{SessionStore, SessionStoreError, SessionWriter, SessionWriterError};

#[test]
fn truncated_session_copy_is_rejected_without_overwriting_either_database() {
    let owner = NonZeroU128::new(1).unwrap();
    let original = tempfile::tempdir().unwrap();
    let copy = tempfile::tempdir().unwrap();
    let mut store = SessionStore::create_new(original.path(), owner).unwrap();
    let payload = vec![0x42; 128 * 1024];
    assert_eq!(store.commit_latest(0, &payload).unwrap(), 1);
    // Close the only connection so SQLite checkpoints its WAL before copying.
    drop(store);
    assert!(!original.path().join("browser.sqlite-wal").exists());

    let source_path = original.path().join("browser.sqlite");
    let copy_path = copy.path().join("browser.sqlite");
    let original_bytes = fs::read(&source_path).unwrap();
    fs::copy(&source_path, &copy_path).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&copy_path).unwrap();
    file.set_len((original_bytes.len() / 2) as u64).unwrap();
    drop(file);
    let truncated = fs::read(&copy_path).unwrap();
    assert!(!truncated.is_empty());
    assert_eq!(truncated, &original_bytes[..truncated.len()]);

    assert!(matches!(
        SessionStore::read_existing(copy.path(), owner),
        Err(SessionStoreError::MalformedDatabase)
    ));
    assert_eq!(fs::read(&copy_path).unwrap(), truncated);
    assert!(matches!(
        SessionStore::open_writer(copy.path(), owner),
        Err(SessionStoreError::MalformedDatabase)
    ));
    assert_eq!(fs::read(&copy_path).unwrap(), truncated);
    assert!(matches!(
        SessionWriter::open_writer(copy.path().to_owned(), owner),
        Err(SessionWriterError::Storage(
            SessionStoreError::MalformedDatabase
        ))
    ));
    assert_eq!(fs::read(&copy_path).unwrap(), truncated);
    assert!(matches!(
        SessionStore::create_new(copy.path(), owner),
        Err(SessionStoreError::AlreadyExists)
    ));
    assert_eq!(fs::read(&copy_path).unwrap(), truncated);
    assert!(!copy.path().join(".aether-writer.lock").exists());

    let intact = SessionStore::read_existing(original.path(), owner)
        .unwrap()
        .unwrap();
    assert_eq!(
        (intact.revision(), intact.payload()),
        (1, payload.as_slice())
    );
    assert_eq!(fs::read(&source_path).unwrap(), original_bytes);
}
