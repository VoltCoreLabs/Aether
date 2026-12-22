//! Explicit pre-migration backup of an already owned V1 store. No schema changes.

use std::{fs, io, path::Path};

use rusqlite::{
    OpenFlags,
    backup::{Backup, StepResult},
};

use super::{
    DATABASE, SessionStore, SessionStoreError, configure_writer, inspect_legacy, inspect_read_only,
    open, regular_file_if_present, require_new,
};

// A valid payload is capped at 8 MiB. Bound the complete physical image too:
// SQLite can retain free pages unrelated to the current logical row.
const MAX_IMAGE_BYTES: i64 = 64 * 1024 * 1024;

impl SessionStore {
    /// Back up this exact V1 revision to `browser.sqlite` in a separately
    /// provisioned, owner-private local directory. Does not provision a profile,
    /// migrate data, replace an existing file, or copy raw WAL sidecars.
    ///
    /// Run on a control/storage thread, not the UI loop. The caller must prevent
    /// untrusted changes to both directory trees, as for [Self::open_writer].
    /// The destination must support same-filesystem hard links. Logical contents,
    /// including the owner and revision, are retained; this is not a redacted
    /// export. An interrupted process can leave a private staging directory.
    /// No power-loss durability of the published directory entry is promised.
    pub fn backup_v1(
        &mut self,
        destination: &Path,
        expected_revision: i64,
    ) -> Result<(), SessionStoreError> {
        let tx = self.connection.transaction()?;
        // Establish one read snapshot before using the native online backup API.
        let record = inspect_legacy(&tx, self.owner, true)?;
        if record.revision != expected_revision {
            return Err(SessionStoreError::StaleRevision);
        }
        let pages: i64 = tx.pragma_query_value(None, "page_count", |r| r.get(0))?;
        let size: i64 = tx.pragma_query_value(None, "page_size", |r| r.get(0))?;
        if !matches!(pages.checked_mul(size), Some(1..=MAX_IMAGE_BYTES)) {
            return Err(SessionStoreError::BackupTooLarge);
        }
        require_unclaimed(destination)?;
        let mut builder = tempfile::Builder::new();
        builder.prefix(".aether-v1-backup-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let stage = builder.tempdir_in(destination)?;
        let image = stage.path().join(DATABASE);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        drop(options.open(&image)?);
        let mut output = open(&image, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        {
            let backup = Backup::new(&tx, &mut output)?;
            loop {
                match backup.step(128)? {
                    StepResult::Done => break,
                    StepResult::More => continue,
                    StepResult::Busy | StepResult::Locked => {
                        return Err(SessionStoreError::DatabaseBusy);
                    }
                    _ => return Err(SessionStoreError::MalformedDatabase),
                }
            }
        }
        tx.commit()?;
        // A provider can preserve the destination's original journal mode.
        // Set WAL on the private staging image, never on a user's existing file.
        configure_writer(&output, true)?;
        let checkpoint: (i64, i64, i64) =
            output.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        if checkpoint != (0, 0, 0) {
            return Err(SessionStoreError::DatabaseBusy);
        }
        output.close().map_err(|(_, e)| e)?;
        let copied = inspect_read_only(&image, |connection| {
            inspect_legacy(connection, self.owner, true)
        })?;
        if copied.revision != record.revision || copied.payload != record.payload {
            return Err(SessionStoreError::MalformedDatabase);
        }
        fs::OpenOptions::new()
            .write(true)
            .open(&image)?
            .sync_all()?;

        require_unclaimed(destination)?;
        // One no-replace namespace operation: racing creators cannot be
        // overwritten, and readers never see a partially copied database.
        fs::hard_link(&image, destination.join(DATABASE)).map_err(|err| {
            if err.kind() == io::ErrorKind::AlreadyExists {
                SessionStoreError::AlreadyExists
            } else {
                err.into()
            }
        })
    }
}

fn require_unclaimed(destination: &Path) -> Result<(), SessionStoreError> {
    require_new(destination)?;
    // Even an otherwise empty directory reserved by another profile writer is
    // not a backup destination. Never create or remove its shared lock file.
    if regular_file_if_present(&destination.join(super::LOCK_FILE))? {
        return Err(SessionStoreError::AlreadyExists);
    }
    Ok(())
}
