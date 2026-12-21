use std::{
    error::Error,
    fmt,
    fs::{File, OpenOptions, TryLockError},
    io,
    path::Path,
};

pub(super) const LOCK_FILE: &str = ".aether-writer.lock";

/// Exclusive writer guard for a single local profile directory.
///
/// This lock coordinates cooperating writers, not access to profile contents.
/// Keep it alive for all writes. Dropping it closes the unshared file handle
/// and releases the OS lock. Never remove or replace the lock file while any
/// writer could be using the directory.
#[must_use = "keep the profile writer guard alive while writing"]
pub struct ProfileWriteGuard {
    _lock: File,
}

#[derive(Debug)]
pub enum ProfileWriteError {
    /// Another handle holds the writer lock.
    Busy,
    /// The directory or lock file could not be opened or locked.
    Io(io::Error),
}

impl fmt::Display for ProfileWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => f.write_str("profile already has a writer"),
            Self::Io(error) => write!(f, "could not lock profile for writing: {error}"),
        }
    }
}

impl Error for ProfileWriteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Busy => None,
            Self::Io(error) => Some(error),
        }
    }
}

impl ProfileWriteGuard {
    /// Try to acquire an exclusive lock without waiting for another writer.
    ///
    /// The caller must supply an already existing, trusted, absolute local
    /// profile directory and prevent replacement of it or its lock file.
    /// This does not resolve or validate profile identities, create directories,
    /// or enforce sandboxing. The lock file is created empty if absent; it is
    /// never written, truncated, or removed by this guard.
    pub fn try_acquire(profile_dir: &Path) -> Result<Self, ProfileWriteError> {
        if !profile_dir.is_absolute() {
            return Err(ProfileWriteError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "profile directory must be absolute",
            )));
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(profile_dir.join(LOCK_FILE))
            .map_err(ProfileWriteError::Io)?;
        match lock.try_lock() {
            Ok(()) => Ok(Self { _lock: lock }),
            Err(TryLockError::WouldBlock) => Err(ProfileWriteError::Busy),
            Err(TryLockError::Error(error)) => Err(ProfileWriteError::Io(error)),
        }
    }
}
