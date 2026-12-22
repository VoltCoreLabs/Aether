//! One versioned, whole-session record in an app-provisioned local profile.
//!
//! This storage-only API does not determine the active or private profile,
//! serialize BrowserState, or provision directories. The caller must supply
//! an existing trusted local directory and the expected persistent UUID from
//! the same verified regular profile. An untrusted process must not be able
//! to replace anything in that tree. Path checks are not race-proof.

use std::{
    fmt,
    fs::{self, Metadata, OpenOptions},
    io,
    num::NonZeroU128,
    path::{Component, Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, ErrorCode, OpenFlags, TransactionBehavior, params};

use super::{ProfileWriteError, ProfileWriteGuard, profile_writer::LOCK_FILE};

mod backup_v1;
pub(super) mod workspace_v2;

pub const MAX_SESSION_PAYLOAD: usize = 8 * 1024 * 1024;

const APPLICATION_ID: i64 = 0x4145_5448; // AETH
const SCHEMA_VERSION: i64 = 1;
const PAYLOAD_VERSION: i64 = 1;
const DATABASE: &str = "browser.sqlite";
const BUSY_TIMEOUT: Duration = Duration::from_millis(50);

const SCHEMA_V1: &str = "CREATE TABLE session_snapshot (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    owner BLOB NOT NULL CHECK (length(owner) = 16 AND owner <> zeroblob(16)),
    revision INTEGER NOT NULL CHECK (revision >= 0),
    payload_format INTEGER,
    payload BLOB,
    CHECK ((revision = 0 AND payload_format IS NULL AND payload IS NULL)
        OR (revision > 0 AND payload_format IS NOT NULL AND payload_format > 0
            AND payload IS NOT NULL AND length(payload) <= 8388608))
) STRICT";

/// Payload bytes already encoded by the caller in the supported format.
#[derive(Clone, Eq, PartialEq)]
pub struct SessionSnapshot {
    revision: i64,
    payload: Vec<u8>,
}

impl fmt::Debug for SessionSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionSnapshot")
            .field("revision", &self.revision)
            .field("payload_bytes", &self.payload.len())
            .finish()
    }
}

impl SessionSnapshot {
    pub fn revision(&self) -> i64 {
        self.revision
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

#[derive(Debug)]
pub enum SessionStoreError {
    UntrustedPath,
    Missing,
    AlreadyExists,
    ProfileBusy,
    DatabaseBusy,
    DatabaseFull,
    ForeignDatabase,
    UnsupportedSchema,
    UnsupportedPayload,
    UnsupportedJournal,
    ProfileMismatch,
    MalformedDatabase,
    SnapshotTooLarge,
    BackupTooLarge,
    RevisionExhausted,
    StaleRevision,
    /// A failed COMMIT is not reported as success or retried automatically.
    CommitUnconfirmed(rusqlite::Error),
    Io(io::Error),
    Sqlite(rusqlite::Error),
}

impl fmt::Display for SessionStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UntrustedPath => "session storage path is not trusted",
            Self::Missing => "profile database does not exist",
            Self::AlreadyExists => "profile database or a sidecar already exists",
            Self::ProfileBusy => "profile already has a writer",
            Self::DatabaseBusy => "SQLite is busy",
            Self::DatabaseFull => "SQLite could not allocate database pages",
            Self::ForeignDatabase => "database is not a recognized Aether database",
            Self::UnsupportedSchema => "unsupported database schema version",
            Self::UnsupportedPayload => "unsupported session payload version",
            Self::UnsupportedJournal => "session storage requires WAL journal mode",
            Self::ProfileMismatch => "database belongs to a different profile",
            Self::MalformedDatabase => "invalid session storage metadata",
            Self::SnapshotTooLarge => "session snapshot exceeds the size limit",
            Self::BackupTooLarge => "physical backup exceeds the size limit",
            Self::RevisionExhausted => "session snapshot revision is exhausted",
            Self::StaleRevision => "session snapshot revision changed before commit",
            Self::CommitUnconfirmed(_) => "session snapshot commit was not confirmed",
            Self::Io(_) => "session storage I/O failed",
            Self::Sqlite(_) => "session database operation failed",
        })
    }
}

impl std::error::Error for SessionStoreError {}

impl From<io::Error> for SessionStoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<rusqlite::Error> for SessionStoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::DatabaseBusy,
            Some(ErrorCode::DiskFull) => Self::DatabaseFull,
            Some(ErrorCode::NotADatabase) => Self::ForeignDatabase,
            Some(ErrorCode::DatabaseCorrupt) => Self::MalformedDatabase,
            _ => Self::Sqlite(error),
        }
    }
}

/// A sole cooperating writer. The connection drops before the profile lock.
pub struct SessionStore {
    connection: Connection,
    _guard: ProfileWriteGuard,
    owner: NonZeroU128,
}

impl SessionStore {
    /// Explicitly initialize a new store without replacing any existing file.
    /// A failed initialization may leave an unrecognized database for explicit
    /// recovery; neither opening nor another create will silently adopt it.
    pub fn create_new(root: &Path, owner: NonZeroU128) -> Result<Self, SessionStoreError> {
        Self::create_with_schema(root, owner, SCHEMA_VERSION, |_| Ok(()))
    }

    fn create_with_schema(
        root: &Path,
        owner: NonZeroU128,
        schema_version: i64,
        install_catalog: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<(), SessionStoreError>,
    ) -> Result<Self, SessionStoreError> {
        require_new(root)?;
        let guard = acquire(root)?;
        require_new(root)?;

        let path = root.join(DATABASE);
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    SessionStoreError::AlreadyExists
                } else {
                    error.into()
                }
            })?;
        let mut connection = open(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        configure_writer(&connection, true)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute(SCHEMA_V1, [])?;
        transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
        transaction.pragma_update(None, "user_version", schema_version)?;
        transaction.execute(
            "INSERT INTO session_snapshot (singleton, owner, revision) VALUES (1, ?1, 0)",
            [owner.get().to_be_bytes()],
        )?;
        install_catalog(&transaction)?;
        confirm_commit(transaction)?;
        Ok(Self {
            connection,
            _guard: guard,
            owner,
        })
    }

    /// Open an identified existing store, without repairing or migrating it.
    pub fn open_writer(root: &Path, owner: NonZeroU128) -> Result<Self, SessionStoreError> {
        Self::open_with_validation(root, owner, |connection| {
            inspect_legacy(connection, owner, false).map(|_| ())
        })
    }

    fn open_with_validation<E>(
        root: &Path,
        owner: NonZeroU128,
        inspect: impl Fn(&Connection) -> Result<(), E>,
    ) -> Result<Self, E>
    where
        E: From<SessionStoreError>,
    {
        let path = existing_database(root)?;
        // When no lock file exists yet, only a verified store may cause its
        // creation. When it exists, a cooperating writer is rejected first.
        if !regular_file_if_present(&root.join(LOCK_FILE))? {
            inspect_read_only(&path, &inspect)?;
        }
        let guard = acquire(root)?;
        let path = existing_database(root)?;
        inspect_read_only(&path, &inspect)?;
        let connection = open(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        inspect(&connection)?;
        configure_writer(&connection, false)?;
        Ok(Self {
            connection,
            _guard: guard,
            owner,
        })
    }

    /// Read an existing known revision without DB creation, migration, owner
    /// changes, or writable pragmas. SQLite may use WAL sidecar files.
    pub fn read_existing(
        root: &Path,
        owner: NonZeroU128,
    ) -> Result<Option<SessionSnapshot>, SessionStoreError> {
        let path = existing_database(root)?;
        let record =
            inspect_read_only(&path, |connection| inspect_legacy(connection, owner, true))?;
        Ok(record.payload.map(|payload| SessionSnapshot {
            revision: record.revision,
            payload,
        }))
    }

    /// Replace the entire payload only if the expected revision is still current.
    /// Use zero for an initialized store without a snapshot. Recheck the
    /// actual revision before deciding what to do on a stale/unconfirmed write.
    pub fn commit_latest(
        &mut self,
        expected_revision: i64,
        payload: &[u8],
    ) -> Result<i64, SessionStoreError> {
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let revision = stage_latest(&transaction, self.owner, expected_revision, payload)?;
        confirm_commit(transaction)?;
        Ok(revision)
    }
}

fn confirm_commit(transaction: rusqlite::Transaction<'_>) -> Result<(), SessionStoreError> {
    transaction
        .commit()
        .map_err(SessionStoreError::CommitUnconfirmed)
}

fn acquire(root: &Path) -> Result<ProfileWriteGuard, SessionStoreError> {
    ProfileWriteGuard::try_acquire(root).map_err(|error| match error {
        ProfileWriteError::Busy => SessionStoreError::ProfileBusy,
        ProfileWriteError::Io(error) => error.into(),
    })
}

fn open(path: &Path, flags: OpenFlags) -> Result<Connection, SessionStoreError> {
    let connection = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    Ok(connection)
}

fn configure_writer(connection: &Connection, fresh: bool) -> Result<(), SessionStoreError> {
    if fresh {
        let mode: String = connection.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(SessionStoreError::UnsupportedJournal);
        }
    } else {
        require_wal(connection)?;
    }
    connection.pragma_update(None, "synchronous", "FULL")?;
    connection.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}

fn require_wal(connection: &Connection) -> Result<(), SessionStoreError> {
    let mode: String = connection.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
    if mode.eq_ignore_ascii_case("wal") {
        Ok(())
    } else {
        Err(SessionStoreError::UnsupportedJournal)
    }
}

fn inspect_read_only<T, E>(
    path: &Path,
    inspect: impl FnOnce(&Connection) -> Result<T, E>,
) -> Result<T, E>
where
    E: From<SessionStoreError>,
{
    let mut connection = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let transaction = connection.transaction().map_err(SessionStoreError::from)?;
    inspect(&transaction)
}

fn inspect_legacy(
    connection: &Connection,
    owner: NonZeroU128,
    payload: bool,
) -> Result<Record, SessionStoreError> {
    validate_schema(connection)?;
    require_wal(connection)?;
    read_record(connection, owner, payload)
}

fn validate_schema(connection: &Connection) -> Result<(), SessionStoreError> {
    validate_database_identity(connection, SCHEMA_VERSION)?;
    require_schema_objects(connection, &[("table", "session_snapshot", SCHEMA_V1)])
}

fn validate_database_identity(
    connection: &Connection,
    schema_version: i64,
) -> Result<(), SessionStoreError> {
    let application: i64 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
    if application != APPLICATION_ID {
        return Err(SessionStoreError::ForeignDatabase);
    }
    let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version != schema_version {
        return Err(SessionStoreError::UnsupportedSchema);
    }
    Ok(())
}

fn require_schema_objects(
    connection: &Connection,
    expected: &[(&str, &str, &str)],
) -> Result<(), SessionStoreError> {
    let count: i64 =
        connection.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
    if usize::try_from(count).ok() != Some(expected.len()) {
        return Err(SessionStoreError::MalformedDatabase);
    }
    // Compare inside SQLite; only a boolean crosses the API, not persisted DDL.
    let mut query = connection.prepare(
        "SELECT EXISTS (
            SELECT 1 FROM sqlite_schema
            WHERE type = ?1 AND name = ?2 AND sql COLLATE BINARY = ?3
        )",
    )?;
    for &(kind, name, sql) in expected {
        let exact: bool = query.query_row(params![kind, name, sql], |r| r.get(0))?;
        if !exact {
            return Err(SessionStoreError::MalformedDatabase);
        }
    }
    Ok(())
}

struct Record {
    revision: i64,
    payload: Option<Vec<u8>>,
}

fn read_record(
    connection: &Connection,
    owner: NonZeroU128,
    include_payload: bool,
) -> Result<Record, SessionStoreError> {
    let mut query = connection.prepare(
        "SELECT singleton, owner, revision, payload_format, typeof(payload), length(payload),
                CASE WHEN ?1 AND length(payload) <= ?2 THEN payload ELSE NULL END
         FROM session_snapshot",
    )?;
    let cap = MAX_SESSION_PAYLOAD as i64;
    let mut rows = query.query(params![include_payload, cap])?;
    let row = rows.next()?.ok_or(SessionStoreError::MalformedDatabase)?;
    let singleton: i64 = row.get(0)?;
    let stored = match row.get_ref(1)? {
        rusqlite::types::ValueRef::Blob(value) if value.len() == 16 && value != [0; 16] => value,
        _ => return Err(SessionStoreError::MalformedDatabase),
    };
    if singleton != 1 {
        return Err(SessionStoreError::MalformedDatabase);
    }
    if stored != owner.get().to_be_bytes() {
        return Err(SessionStoreError::ProfileMismatch);
    }
    let revision: i64 = row.get(2)?;
    let version: Option<i64> = row.get(3)?;
    let kind: String = row.get(4)?;
    let size: Option<i64> = row.get(5)?;
    let payload = match (revision, version, size) {
        (0, None, None) if kind == "null" => None,
        (1.., Some(format), Some(size)) if kind == "blob" => {
            if format != PAYLOAD_VERSION {
                return Err(SessionStoreError::UnsupportedPayload);
            }
            if !(0..=cap).contains(&size) {
                return Err(SessionStoreError::SnapshotTooLarge);
            }
            if include_payload {
                Some(row.get(6)?)
            } else {
                None
            }
        }
        _ => return Err(SessionStoreError::MalformedDatabase),
    };
    if rows.next()?.is_some() {
        return Err(SessionStoreError::MalformedDatabase);
    }
    Ok(Record { revision, payload })
}

fn stage_latest(
    transaction: &rusqlite::Transaction<'_>,
    owner: NonZeroU128,
    expected_revision: i64,
    payload: &[u8],
) -> Result<i64, SessionStoreError> {
    validate_schema(transaction)?;
    let current = read_record(transaction, owner, false)?.revision;
    let next = next_revision(current, expected_revision, payload)?;
    write_record(transaction, owner, current, next, payload)?;
    Ok(next)
}

fn next_revision(
    current: i64,
    expected_revision: i64,
    payload: &[u8],
) -> Result<i64, SessionStoreError> {
    if current != expected_revision {
        return Err(SessionStoreError::StaleRevision);
    }
    if payload.len() > MAX_SESSION_PAYLOAD {
        return Err(SessionStoreError::SnapshotTooLarge);
    }
    current
        .checked_add(1)
        .ok_or(SessionStoreError::RevisionExhausted)
}

fn write_record(
    transaction: &rusqlite::Transaction<'_>,
    owner: NonZeroU128,
    current: i64,
    next: i64,
    payload: &[u8],
) -> Result<(), SessionStoreError> {
    let changed = transaction.execute(
        "UPDATE session_snapshot SET revision = ?1, payload_format = ?2, payload = ?3
         WHERE singleton = 1 AND owner = ?4 AND revision = ?5",
        params![
            next,
            PAYLOAD_VERSION,
            payload,
            owner.get().to_be_bytes(),
            current
        ],
    )?;
    if changed != 1 {
        return Err(SessionStoreError::MalformedDatabase);
    }
    Ok(())
}

fn checked_paths(root: &Path) -> Result<bool, SessionStoreError> {
    if !root.is_absolute() || root.components().any(|part| part == Component::ParentDir) {
        return Err(SessionStoreError::UntrustedPath);
    }
    #[cfg(windows)]
    if !matches!(
        root.components().next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_))
    ) {
        return Err(SessionStoreError::UntrustedPath);
    }
    for dir in root.ancestors().filter(|dir| dir.is_absolute()) {
        let meta = fs::symlink_metadata(dir)?;
        if !meta.is_dir() || link_like(&meta) {
            return Err(SessionStoreError::UntrustedPath);
        }
    }
    regular_file_if_present(&root.join(LOCK_FILE))?;
    for suffix in ["-wal", "-shm", "-journal"] {
        regular_file_if_present(&root.join(format!("{DATABASE}{suffix}")))?;
    }
    regular_file_if_present(&root.join(DATABASE))
}

fn existing_database(root: &Path) -> Result<PathBuf, SessionStoreError> {
    if !checked_paths(root)? {
        return Err(SessionStoreError::Missing);
    }
    Ok(root.join(DATABASE))
}

fn require_new(root: &Path) -> Result<(), SessionStoreError> {
    if checked_paths(root)? {
        return Err(SessionStoreError::AlreadyExists);
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        if regular_file_if_present(&root.join(format!("{DATABASE}{suffix}")))? {
            return Err(SessionStoreError::AlreadyExists);
        }
    }
    Ok(())
}

fn regular_file_if_present(path: &Path) -> Result<bool, SessionStoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !link_like(&meta) => Ok(true),
        Ok(_) => Err(SessionStoreError::UntrustedPath),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn link_like(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncommitted_b_is_invisible_and_after_reopen_only_complete_a_survives() {
        let dir = tempfile::tempdir().unwrap();
        let owner = NonZeroU128::new(1).unwrap();
        let root = dir.path();
        let mut store = SessionStore::create_new(root, owner).unwrap();
        store.commit_latest(0, b"complete A").unwrap();
        let a = SessionStore::read_existing(root, owner).unwrap().unwrap();

        let transaction = store
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        assert_eq!(
            stage_latest(&transaction, owner, 1, b"complete B").unwrap(),
            2
        );
        assert_eq!(
            SessionStore::read_existing(root, owner).unwrap(),
            Some(a.clone())
        );
        drop(transaction);
        drop(store);
        assert_eq!(SessionStore::read_existing(root, owner).unwrap(), Some(a));

        let mut store = SessionStore::open_writer(root, owner).unwrap();
        assert_eq!(store.commit_latest(1, b"complete B").unwrap(), 2);
        drop(store);
        let b = SessionStore::read_existing(root, owner).unwrap().unwrap();
        assert_eq!((b.revision(), b.payload()), (2, b"complete B".as_slice()));
    }

    #[test]
    fn sqlite_full_rolls_back_the_attempt_and_reopen_keeps_a_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let owner = NonZeroU128::new(9).unwrap();
        let root = dir.path();
        let mut store = SessionStore::create_new(root, owner).unwrap();
        store.commit_latest(0, b"complete A").unwrap();
        let before = SessionStore::read_existing(root, owner).unwrap();
        let current: i64 = store
            .connection
            .pragma_query_value(None, "page_count", |r| r.get(0))
            .unwrap();
        store
            .connection
            .pragma_update(None, "max_page_count", current)
            .unwrap();
        let cap: i64 = store
            .connection
            .pragma_query_value(None, "max_page_count", |r| r.get(0))
            .unwrap();
        assert_eq!(cap, current);
        assert!(matches!(
            store.commit_latest(1, &vec![0x42; 128 * 1024]),
            Err(SessionStoreError::DatabaseFull)
        ));
        assert_eq!(SessionStore::read_existing(root, owner).unwrap(), before);
        drop(store);

        assert_eq!(SessionStore::read_existing(root, owner).unwrap(), before);
        let mut store = SessionStore::open_writer(root, owner).unwrap();
        assert_eq!(store.commit_latest(1, b"complete B").unwrap(), 2);
    }
}
