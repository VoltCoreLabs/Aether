//! Fresh profile-store schema v2: one committed workspace catalog and snapshot.
//!
//! The storage repository does not decode the opaque domain V1 snapshot.
//! The sole profile/session service pairs the exact, ordered catalog keys with
//! that snapshot before committing and checks the pair again before restore.

use std::{collections::HashSet, fmt, num::NonZeroU128, path::Path};

use rusqlite::{Connection, Transaction, TransactionBehavior, params, types::ValueRef};

use super::{
    SCHEMA_V1, SessionSnapshot, SessionStore, SessionStoreError, existing_database,
    inspect_read_only, next_revision, read_record, require_schema_objects, require_wal,
    validate_database_identity, write_record,
};

const SCHEMA_VERSION: i64 = 2;
const MAX_WORKSPACES: usize = 128;
const MAX_NAME_BYTES: usize = 4096;

const CATALOG_STATE: &str = "CREATE TABLE workspace_catalog_state (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1) REFERENCES session_snapshot(singleton),
    key_high_water BLOB NOT NULL CHECK (length(key_high_water) = 16)
) STRICT";

const CATALOG: &str = "CREATE TABLE workspace_catalog (
    ordinal INTEGER PRIMARY KEY CHECK (ordinal >= 0),
    workspace_key BLOB NOT NULL CHECK (length(workspace_key) = 16 AND workspace_key <> zeroblob(16)),
    name TEXT NOT NULL CHECK (length(CAST(name AS BLOB)) BETWEEN 1 AND 4096)
) STRICT";

const CATALOG_KEYS: &str =
    "CREATE UNIQUE INDEX workspace_catalog_key ON workspace_catalog(workspace_key)";

const OBJECTS: &[(&str, &str, &str)] = &[
    ("table", "session_snapshot", SCHEMA_V1),
    ("table", "workspace_catalog_state", CATALOG_STATE),
    ("table", "workspace_catalog", CATALOG),
    ("index", "workspace_catalog_key", CATALOG_KEYS),
];

#[derive(Clone, Eq, PartialEq)]
pub struct WorkspaceCatalogEntry {
    pub key: NonZeroU128,
    pub name: String,
}

#[derive(Clone, Eq, PartialEq)]
pub struct WorkspaceSession {
    catalog: Vec<WorkspaceCatalogEntry>,
    high_water: u128,
    snapshot: Option<SessionSnapshot>,
}

impl fmt::Debug for WorkspaceCatalogEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkspaceCatalogEntry")
            .field("name_bytes", &self.name.len())
            .finish()
    }
}

impl fmt::Debug for WorkspaceSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let snapshot = self.snapshot.as_ref();
        f.debug_struct("WorkspaceSession")
            .field("workspace_count", &self.catalog.len())
            .field("revision", &snapshot.map_or(0, SessionSnapshot::revision))
            .field(
                "payload_bytes",
                &snapshot.map_or(0, |row| row.payload().len()),
            )
            .finish()
    }
}

impl WorkspaceSession {
    /// All workspaces, including empty ones, in committed order.
    pub fn catalog(&self) -> &[WorkspaceCatalogEntry] {
        &self.catalog
    }

    /// The greatest key ever issued for this store, or zero initially.
    /// A proposed next key is not issued before its bundle commits.
    pub fn high_water(&self) -> u128 {
        self.high_water
    }

    /// The snapshot committed in the same revision as this catalog.
    pub fn snapshot(&self) -> Option<&SessionSnapshot> {
        self.snapshot.as_ref()
    }
}

#[derive(Debug)]
pub enum WorkspaceSessionError {
    Storage(SessionStoreError),
    InvalidCatalog,
    RetiredKey,
    NonSequentialKey,
    KeyExhausted,
}

impl fmt::Display for WorkspaceSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Storage(error) => fmt::Display::fmt(error, f),
            Self::InvalidCatalog => f.write_str("workspace catalog is invalid"),
            Self::RetiredKey => f.write_str("workspace key was already retired"),
            Self::NonSequentialKey => f.write_str("workspace key is not the next issued key"),
            Self::KeyExhausted => f.write_str("workspace keys are exhausted"),
        }
    }
}

impl std::error::Error for WorkspaceSessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Storage(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SessionStoreError> for WorkspaceSessionError {
    fn from(error: SessionStoreError) -> Self {
        Self::Storage(error)
    }
}

impl From<rusqlite::Error> for WorkspaceSessionError {
    fn from(error: rusqlite::Error) -> Self {
        SessionStoreError::from(error).into()
    }
}

/// The same sole profile writer as [SessionStore], restricted to schema v2.
/// The caller selects an already trusted local root and verified regular
/// owner. Neither this type nor opening a store establishes those facts.
pub struct WorkspaceSessionStore(SessionStore);

impl WorkspaceSessionStore {
    /// Explicitly create a new store. Never replace or upgrade a v1 store.
    pub fn create_new(root: &Path, owner: NonZeroU128) -> Result<Self, WorkspaceSessionError> {
        let store = SessionStore::create_with_schema(root, owner, SCHEMA_VERSION, |transaction| {
            transaction.execute(CATALOG_STATE, [])?;
            transaction.execute(CATALOG, [])?;
            transaction.execute(CATALOG_KEYS, [])?;
            transaction.execute(
                "INSERT INTO workspace_catalog_state (singleton, key_high_water) VALUES (1, ?1)",
                [0_u128.to_be_bytes()],
            )?;
            Ok(())
        })?;
        Ok(Self(store))
    }

    /// Open a known v2 writer, without creation, migration, or repair.
    pub fn open_writer(root: &Path, owner: NonZeroU128) -> Result<Self, WorkspaceSessionError> {
        SessionStore::open_with_validation(root, owner, |connection| {
            read_bundle(connection, owner, false).map(|_| ())
        })
        .map(Self)
    }

    /// Read a v2 catalog and snapshot from one read transaction.
    /// Does not authorize a live profile, write a schema or repair a file.
    /// SQLite may use its normal WAL sidecars.
    pub fn read_existing(
        root: &Path,
        owner: NonZeroU128,
    ) -> Result<WorkspaceSession, WorkspaceSessionError> {
        let path = existing_database(root)?;
        inspect_read_only(&path, |connection| read_bundle(connection, owner, true))
    }

    /// Atomically commit the exact catalog order and the matching opaque
    /// V1 payload under one expected revision. The profile/session service
    /// must validate their ordered keys before submitting this pair.
    ///
    /// Newly added keys must be contiguous after the committed high-water
    /// (regardless of catalog order). Removed keys do not become available.
    /// Any failed or unconfirmed commit must not be retried automatically.
    pub fn commit_bundle(
        &mut self,
        expected_revision: i64,
        catalog: &[WorkspaceCatalogEntry],
        payload: &[u8],
    ) -> Result<i64, WorkspaceSessionError> {
        let transaction = self
            .0
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let revision = stage_bundle(
            &transaction,
            self.0.owner,
            expected_revision,
            catalog,
            payload,
        )?;
        super::confirm_commit(transaction)?;
        Ok(revision)
    }
}

fn validate_schema(connection: &Connection) -> Result<(), SessionStoreError> {
    validate_database_identity(connection, SCHEMA_VERSION)?;
    require_schema_objects(connection, OBJECTS)?;
    require_wal(connection)
}

fn read_bundle(
    connection: &Connection,
    owner: NonZeroU128,
    include_payload: bool,
) -> Result<WorkspaceSession, WorkspaceSessionError> {
    validate_schema(connection)?;
    let record = read_record(connection, owner, include_payload)?;
    let (catalog, high_water) = read_catalog(connection, record.revision)?;
    Ok(WorkspaceSession {
        catalog,
        high_water,
        snapshot: record.payload.map(|payload| SessionSnapshot {
            revision: record.revision,
            payload,
        }),
    })
}

fn read_catalog(
    connection: &Connection,
    revision: i64,
) -> Result<(Vec<WorkspaceCatalogEntry>, u128), WorkspaceSessionError> {
    use WorkspaceSessionError::InvalidCatalog;
    let mut query =
        connection.prepare("SELECT singleton, key_high_water FROM workspace_catalog_state")?;
    let mut rows = query.query([])?;
    let row = rows.next()?.ok_or(InvalidCatalog)?;
    if row.get::<_, i64>(0)? != 1 {
        return Err(InvalidCatalog);
    }
    let high_water = read_key_bits(row.get_ref(1)?)?;
    if rows.next()?.is_some() {
        return Err(InvalidCatalog);
    }

    let mut query = connection.prepare(
        "SELECT ordinal, workspace_key,
                CASE WHEN length(CAST(name AS BLOB)) BETWEEN 1 AND ?1 THEN name ELSE NULL END
         FROM workspace_catalog ORDER BY ordinal LIMIT ?2",
    )?;
    let mut rows = query.query(params![MAX_NAME_BYTES as i64, MAX_WORKSPACES as i64 + 1])?;
    let mut catalog = Vec::new();
    while let Some(row) = rows.next()? {
        if catalog.len() >= MAX_WORKSPACES || row.get::<_, i64>(0)? != catalog.len() as i64 {
            return Err(InvalidCatalog);
        }
        let key = NonZeroU128::new(read_key_bits(row.get_ref(1)?)?).ok_or(InvalidCatalog)?;
        if key.get() > high_water {
            return Err(InvalidCatalog);
        }
        let name: Option<String> = row.get(2)?;
        catalog.push(WorkspaceCatalogEntry {
            key,
            name: name.ok_or(InvalidCatalog)?,
        });
    }
    validate_catalog(&catalog)?;
    if revision == 0 && (high_water != 0 || !catalog.is_empty()) {
        return Err(InvalidCatalog);
    }
    Ok((catalog, high_water))
}

fn read_key_bits(value: ValueRef<'_>) -> Result<u128, WorkspaceSessionError> {
    let ValueRef::Blob(bytes) = value else {
        return Err(WorkspaceSessionError::InvalidCatalog);
    };
    let bits = bytes
        .try_into()
        .map_err(|_| WorkspaceSessionError::InvalidCatalog)?;
    Ok(u128::from_be_bytes(bits))
}

pub(crate) fn validate_catalog(
    catalog: &[WorkspaceCatalogEntry],
) -> Result<(), WorkspaceSessionError> {
    use WorkspaceSessionError::InvalidCatalog;
    if catalog.len() > MAX_WORKSPACES {
        return Err(InvalidCatalog);
    }
    let mut keys = HashSet::with_capacity(catalog.len());
    for workspace in catalog {
        if workspace.name.is_empty()
            || workspace.name.len() > MAX_NAME_BYTES
            || workspace.name.trim() != workspace.name
            || workspace.name.contains('\0')
            || !keys.insert(workspace.key)
        {
            return Err(InvalidCatalog);
        }
    }
    Ok(())
}

fn next_high_water(
    previous: &[WorkspaceCatalogEntry],
    catalog: &[WorkspaceCatalogEntry],
    mut high_water: u128,
) -> Result<u128, WorkspaceSessionError> {
    use WorkspaceSessionError::{KeyExhausted, NonSequentialKey, RetiredKey};
    let existing: HashSet<_> = previous.iter().map(|entry| entry.key).collect();
    let mut keys: Vec<_> = catalog
        .iter()
        .filter_map(|entry| (!existing.contains(&entry.key)).then_some(entry.key.get()))
        .collect();
    keys.sort_unstable();
    for key in keys {
        let next = high_water.checked_add(1).ok_or(KeyExhausted)?;
        if key < next {
            return Err(RetiredKey);
        }
        if key != next {
            return Err(NonSequentialKey);
        }
        high_water = next;
    }
    Ok(high_water)
}

fn stage_bundle(
    transaction: &Transaction<'_>,
    owner: NonZeroU128,
    expected_revision: i64,
    catalog: &[WorkspaceCatalogEntry],
    payload: &[u8],
) -> Result<i64, WorkspaceSessionError> {
    validate_schema(transaction)?;
    let current = read_record(transaction, owner, false)?.revision;
    let next = next_revision(current, expected_revision, payload)?;
    validate_catalog(catalog)?;
    let (old_catalog, old_key) = read_catalog(transaction, current)?;
    let new_key = next_high_water(&old_catalog, catalog, old_key)?;

    transaction.execute("DELETE FROM workspace_catalog", [])?;
    {
        let mut insert = transaction.prepare(
            "INSERT INTO workspace_catalog (ordinal, workspace_key, name) VALUES (?1, ?2, ?3)",
        )?;
        for (ordinal, entry) in catalog.iter().enumerate() {
            insert.execute(params![
                ordinal as i64,
                entry.key.get().to_be_bytes(),
                entry.name
            ])?;
        }
    }
    let changed = transaction.execute(
        "UPDATE workspace_catalog_state SET key_high_water = ?1 WHERE singleton = 1 AND key_high_water = ?2",
        params![new_key.to_be_bytes(), old_key.to_be_bytes()],
    )?;
    if changed != 1 {
        return Err(WorkspaceSessionError::InvalidCatalog);
    }
    write_record(transaction, owner, current, next, payload)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: NonZeroU128 = NonZeroU128::new(1).unwrap();

    fn space(key: u128, name: &str) -> WorkspaceCatalogEntry {
        WorkspaceCatalogEntry {
            key: NonZeroU128::new(key).unwrap(),
            name: name.into(),
        }
    }

    #[test]
    fn dropping_staged_bundle_leaves_old_catalog_payload_revision_and_issued_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
        writer.commit_bundle(0, &[space(1, "A")], b"old").unwrap();
        let before = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
        let proposed = [space(2, "New"), space(1, "Renamed")];

        let tx = writer
            .0
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        assert_eq!(
            stage_bundle(&tx, OWNER, 1, &proposed, b"staged").unwrap(),
            2
        );
        let staged = read_bundle(&tx, OWNER, true).unwrap();
        assert_eq!(staged.catalog(), proposed);
        assert_eq!(staged.high_water(), 2);
        assert_eq!(staged.snapshot().unwrap().payload(), b"staged");
        assert_eq!(
            WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
            before
        );
        drop(tx);
        drop(writer);
        assert_eq!(
            WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
            before
        );

        let mut writer = WorkspaceSessionStore::open_writer(dir.path(), OWNER).unwrap();
        assert_eq!(writer.commit_bundle(1, &proposed, b"committed").unwrap(), 2);
        let after = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
        assert_eq!(after.catalog(), proposed);
        assert_eq!(after.high_water(), 2);
        assert_eq!(after.snapshot().unwrap().payload(), b"committed");
    }

    #[test]
    fn sqlite_full_after_catalog_update_rolls_back_the_whole_revision() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
        writer.commit_bundle(0, &[space(1, "A")], b"old").unwrap();
        let before = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();

        // Keep enough space for the small staged catalog replacement, but not
        // for the larger payload written at the end of the same transaction.
        let pages: i64 = writer
            .0
            .connection
            .pragma_query_value(None, "page_count", |row| row.get(0))
            .unwrap();
        writer
            .0
            .connection
            .pragma_update(None, "max_page_count", pages)
            .unwrap();
        let proposed = [space(1, "A"), space(2, "B")];
        assert!(matches!(
            writer.commit_bundle(1, &proposed, &vec![0x42; 256 * 1024]),
            Err(WorkspaceSessionError::Storage(
                SessionStoreError::DatabaseFull
            ))
        ));
        assert_eq!(
            WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
            before
        );
        drop(writer);
        assert_eq!(
            WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
            before
        );
        let mut writer = WorkspaceSessionStore::open_writer(dir.path(), OWNER).unwrap();
        assert_eq!(writer.commit_bundle(1, &proposed, b"B").unwrap(), 2);
    }

    #[test]
    fn full_width_key_and_high_water_survive_reopen_and_report_exhaustion() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
        writer.commit_bundle(0, &[], b"empty catalog").unwrap();
        // Represent the high-water of a long-lived fixture without creating
        // all of its earlier workspaces. Only this disposable DB is seeded.
        writer
            .0
            .connection
            .execute(
                "UPDATE workspace_catalog_state SET key_high_water = ?1 WHERE singleton = 1",
                [(u128::MAX - 1).to_be_bytes()],
            )
            .unwrap();
        let before = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
        assert_eq!(before.high_water(), u128::MAX - 1);
        let last = [space(u128::MAX, "Last")];
        assert_eq!(writer.commit_bundle(1, &last, b"last").unwrap(), 2);
        drop(writer);
        let mut writer = WorkspaceSessionStore::open_writer(dir.path(), OWNER).unwrap();
        let committed = WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
        assert_eq!(committed.catalog(), last);
        assert_eq!(committed.high_water(), u128::MAX);

        assert!(matches!(
            writer.commit_bundle(2, &[space(1, "No wrap")], b"invalid"),
            Err(WorkspaceSessionError::KeyExhausted)
        ));
        assert_eq!(
            WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap(),
            committed
        );
        assert_eq!(
            writer
                .commit_bundle(2, &[space(u128::MAX, "Retained")], b"renamed")
                .unwrap(),
            3
        );
    }

    const CHILD_MODE: &str = "AETHER_TEST_WORKSPACE_PRECOMMIT_CHILD";
    const CHILD_PREFIX: &str = "aether-workspace-crash-";
    const PRECOMMIT_EXIT: i32 = 77;

    // Only the child started by this test is ever stopped or reaped.
    struct OwnedBundleChild(std::process::Child);

    impl OwnedBundleChild {
        fn wait_for_exit(&mut self) -> std::process::ExitStatus {
            let start = std::time::Instant::now();
            loop {
                if let Some(status) = self.0.try_wait().unwrap() {
                    return status;
                }
                assert!(
                    start.elapsed() < std::time::Duration::from_secs(8),
                    "owned workspace fixture did not exit"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }

    impl Drop for OwnedBundleChild {
        fn drop(&mut self) {
            if !matches!(self.0.try_wait(), Ok(Some(_))) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }

    #[test]
    #[ignore = "run only as a child of the disposable workspace crash fixture"]
    fn workspace_precommit_child() {
        use std::{env, fs};

        if env::var(CHILD_MODE).as_deref() != Ok("1") {
            return;
        }
        let root = env::current_dir().unwrap();
        let executable = env::current_exe().unwrap();
        assert!(
            root.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(CHILD_PREFIX)
        );
        assert_eq!(
            root.parent().unwrap().canonicalize().unwrap(),
            executable.parent().unwrap().canonicalize().unwrap(),
        );
        let before = WorkspaceSessionStore::read_existing(&root, OWNER).unwrap();
        assert_eq!(before.catalog(), [space(1, "Original")]);
        assert_eq!(before.high_water(), 1);
        assert_eq!(before.snapshot().unwrap().revision(), 1);
        assert_eq!(before.snapshot().unwrap().payload(), b"complete A");

        let mut writer = WorkspaceSessionStore::open_writer(&root, OWNER).unwrap();
        writer
            .0
            .connection
            .pragma_update(None, "cache_size", 8)
            .unwrap();
        writer
            .0
            .connection
            .pragma_update(None, "cache_spill", true)
            .unwrap();
        let wal = root.join("browser.sqlite-wal");
        let old_len = fs::metadata(&wal)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let tx = writer
            .0
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        let next = [space(2, "New"), space(1, "Renamed")];
        assert_eq!(
            stage_bundle(&tx, OWNER, 1, &next, &vec![0xb7; 256 * 1024]).unwrap(),
            2
        );
        // Verify there are real uncommitted WAL pages before exiting without Drop.
        assert!(fs::metadata(wal).unwrap().len() > old_len.max(32));
        std::process::exit(PRECOMMIT_EXIT);
    }

    #[test]
    fn owned_child_exit_before_commit_preserves_the_whole_catalog_bundle() {
        use std::{
            env,
            process::{Command, Stdio},
        };

        let executable = env::current_exe().unwrap();
        let dir = tempfile::Builder::new()
            .prefix(CHILD_PREFIX)
            .tempdir_in(executable.parent().unwrap())
            .unwrap();
        let root = dir.path();
        let mut writer = WorkspaceSessionStore::create_new(root, OWNER).unwrap();
        writer
            .commit_bundle(0, &[space(1, "Original")], b"complete A")
            .unwrap();
        drop(writer);
        let before = WorkspaceSessionStore::read_existing(root, OWNER).unwrap();

        let mut child = OwnedBundleChild(
            Command::new(executable)
                .args([
                    "--exact",
                    "session_snapshot::workspace_v2::tests::workspace_precommit_child",
                    "--ignored",
                ])
                .env(CHILD_MODE, "1")
                .current_dir(root)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        assert_eq!(child.wait_for_exit().code(), Some(PRECOMMIT_EXIT));
        assert_eq!(
            WorkspaceSessionStore::read_existing(root, OWNER).unwrap(),
            before
        );

        let next = [space(2, "New"), space(1, "Renamed")];
        let mut writer = WorkspaceSessionStore::open_writer(root, OWNER).unwrap();
        assert_eq!(writer.commit_bundle(1, &next, b"complete B").unwrap(), 2);
        drop(writer);
        let after = WorkspaceSessionStore::read_existing(root, OWNER).unwrap();
        assert_eq!(after.catalog(), next);
        assert_eq!(after.high_water(), 2);
        let snapshot = after.snapshot().unwrap();
        assert_eq!(
            (snapshot.revision(), snapshot.payload()),
            (2, b"complete B".as_slice())
        );
    }
}
