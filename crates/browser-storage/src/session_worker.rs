//! Owned, bounded writer for the existing SQLite session store.

use std::{
    fmt, io,
    num::NonZeroU128,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel},
    },
    thread::{self, JoinHandle},
};

use crate::{
    MAX_SESSION_PAYLOAD, SessionStore, SessionStoreError, WorkspaceCatalogEntry,
    WorkspaceSessionError, WorkspaceSessionStore, session_snapshot::workspace_v2::validate_catalog,
};

enum WorkerFailure<E> {
    Spawn(io::Error),
    Storage(E),
    CommitPending,
    WorkerStopped,
}

// Keep the V1 public error (including its bare variants) source-compatible.
// Both schema-specific APIs use the same worker lifecycle and diagnostics.
macro_rules! writer_error {
    ($name:ident, $storage:ty) => {
        #[derive(Debug)]
        pub enum $name {
            Spawn(io::Error),
            Storage($storage),
            CommitPending,
            /// Connection ended without confirming the outcome; read the store before retry.
            WorkerStopped,
        }
        impl From<WorkerFailure<$storage>> for $name {
            fn from(error: WorkerFailure<$storage>) -> Self {
                match error {
                    WorkerFailure::Spawn(err) => Self::Spawn(err),
                    WorkerFailure::Storage(err) => Self::Storage(err),
                    WorkerFailure::CommitPending => Self::CommitPending,
                    WorkerFailure::WorkerStopped => Self::WorkerStopped,
                }
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    Self::Spawn(_) => f.write_str("could not start the session writer"),
                    Self::Storage(error) => fmt::Display::fmt(error, f),
                    Self::CommitPending => {
                        f.write_str("the previous session commit result is pending")
                    }
                    Self::WorkerStopped => f.write_str("the session writer stopped unexpectedly"),
                }
            }
        }
        impl std::error::Error for $name {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                match self {
                    Self::Spawn(error) => Some(error),
                    Self::Storage(error) => Some(error),
                    Self::CommitPending | Self::WorkerStopped => None,
                }
            }
        }
    };
}
writer_error!(SessionWriterError, SessionStoreError);
writer_error!(WorkspaceSessionWriterError, WorkspaceSessionError);

// Common transport, independently of the schema. Exactly one admitted request
// and one unobserved reply are retained; only the worker owns the SQLite store.
struct Worker<R, E> {
    commands: Option<SyncSender<R>>,
    results: Receiver<Result<i64, E>>,
    worker: Option<JoinHandle<()>>,
    pending: bool,
}

impl<R, E> Worker<R, E> {
    fn start<S>(
        open: impl FnOnce() -> Result<S, E> + Send + 'static,
        write: impl Fn(&mut S, &R) -> Result<i64, E> + Send + 'static,
    ) -> Result<Self, WorkerFailure<E>>
    where
        R: Send + 'static,
        E: Send + 'static,
    {
        let (startup, started) = sync_channel(1);
        let (commands, requests) = sync_channel::<R>(1);
        let (replies, results) = sync_channel(1);
        let worker = thread::Builder::new()
            .name("aether-session-writer".to_owned())
            .spawn(move || {
                let mut store = match open() {
                    Ok(store) => {
                        if startup.send(Ok(())).is_err() {
                            return;
                        }
                        store
                    }
                    Err(error) => {
                        let _ = startup.send(Err(error));
                        return;
                    }
                };
                for request in requests {
                    let result = write(&mut store, &request);
                    drop(request);
                    if replies.send(result).is_err() {
                        return;
                    }
                }
            })
            .map_err(WorkerFailure::Spawn)?;
        let mut writer = Self {
            commands: Some(commands),
            results,
            worker: Some(worker),
            pending: false,
        };
        match started.recv() {
            Ok(Ok(())) => Ok(writer),
            Ok(Err(error)) => Err(WorkerFailure::Storage(error)),
            Err(_) => {
                writer.join_worker()?;
                Err(WorkerFailure::WorkerStopped)
            }
        }
    }

    fn submit(&mut self, make: impl FnOnce() -> Result<R, E>) -> Result<(), WorkerFailure<E>> {
        if self.pending {
            return Err(WorkerFailure::CommitPending);
        }
        let commands = self.commands.as_ref().ok_or(WorkerFailure::WorkerStopped)?;
        let request = make().map_err(WorkerFailure::Storage)?;
        match commands.try_send(request) {
            Ok(()) => {
                self.pending = true;
                Ok(())
            }
            Err(TrySendError::Full(_)) => Err(WorkerFailure::CommitPending),
            Err(TrySendError::Disconnected(_)) => Err(WorkerFailure::WorkerStopped),
        }
    }

    fn try_take_commit(&mut self) -> Result<Option<i64>, WorkerFailure<E>> {
        if !self.pending {
            return Ok(None);
        }
        match self.results.try_recv() {
            Ok(result) => {
                self.pending = false;
                result.map(Some).map_err(WorkerFailure::Storage)
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(WorkerFailure::WorkerStopped),
        }
    }

    fn shutdown(mut self) -> Result<Option<i64>, WorkerFailure<E>> {
        self.join_worker()?;
        self.try_take_commit()
    }

    fn join_worker(&mut self) -> Result<(), WorkerFailure<E>> {
        drop(self.commands.take());
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| WorkerFailure::WorkerStopped)?;
        }
        Ok(())
    }
}

impl<R, E> Drop for Worker<R, E> {
    fn drop(&mut self) {
        // The outstanding result always fits, even if the caller never polls.
        let _ = self.join_worker();
    }
}

struct Commit {
    expected_revision: i64,
    payload: Arc<[u8]>,
}

impl Commit {
    fn new(expected_revision: i64, payload: Arc<[u8]>) -> Result<Self, SessionStoreError> {
        if payload.len() > MAX_SESSION_PAYLOAD {
            return Err(SessionStoreError::SnapshotTooLarge);
        }
        Ok(Self {
            expected_revision,
            payload,
        })
    }
}

/// A bounded schema-v1 writer for a verified regular profile and a trusted
/// local directory. Startup, shutdown and Drop can wait for disk I/O: keep
/// them on a control thread, not in UI callbacks. Submit and poll do not wait.
pub struct SessionWriter(Worker<Commit, SessionStoreError>);

impl SessionWriter {
    /// Explicitly create a new V1 store, returning only after startup.
    pub fn create_new(root: PathBuf, owner: NonZeroU128) -> Result<Self, SessionWriterError> {
        Self::start(move || SessionStore::create_new(&root, owner))
    }

    /// Open an existing V1 store without creating or migrating it.
    pub fn open_writer(root: PathBuf, owner: NonZeroU128) -> Result<Self, SessionWriterError> {
        Self::start(move || SessionStore::open_writer(&root, owner))
    }

    fn start(
        open: impl FnOnce() -> Result<SessionStore, SessionStoreError> + Send + 'static,
    ) -> Result<Self, SessionWriterError> {
        Worker::start(open, |store, req: &Commit| {
            store.commit_latest(req.expected_revision, &req.payload)
        })
        .map(Self)
        .map_err(Into::into)
    }

    /// Admission does not confirm durability. A second submit is rejected
    /// until the prior outcome has been observed; no retry or coalescing.
    pub fn try_commit(
        &mut self,
        expected_revision: i64,
        payload: Arc<[u8]>,
    ) -> Result<(), SessionWriterError> {
        self.0
            .submit(|| Commit::new(expected_revision, payload))
            .map_err(Into::into)
    }

    /// Poll the single commit result. Storage errors also consume the slot.
    pub fn try_take_commit(&mut self) -> Result<Option<i64>, SessionWriterError> {
        self.0.try_take_commit().map_err(Into::into)
    }

    /// Join and return the actual result of any outstanding commit.
    pub fn shutdown(self) -> Result<Option<i64>, SessionWriterError> {
        self.0.shutdown().map_err(Into::into)
    }
}

struct Bundle {
    catalog: Vec<WorkspaceCatalogEntry>,
    snapshot: Commit,
}

/// One workspace catalog and its session bytes, saved together by the V2
/// store. Requires a trusted provisioned directory and verified regular owner.
/// The caller pairs catalog keys with the opaque domain payload. Do not start,
/// shut down or drop this writer on the UI thread: those operations may wait
/// for I/O. Submit and poll do not wait for SQLite or for channel capacity.
pub struct WorkspaceSessionWriter(Worker<Bundle, WorkspaceSessionError>);

impl WorkspaceSessionWriter {
    /// Create a new V2 store; never replace any existing store.
    pub fn create_new(
        root: PathBuf,
        owner: NonZeroU128,
    ) -> Result<Self, WorkspaceSessionWriterError> {
        Self::start(move || WorkspaceSessionStore::create_new(&root, owner))
    }

    /// Open existing V2 only, without creating, upgrading or repairing.
    pub fn open_writer(
        root: PathBuf,
        owner: NonZeroU128,
    ) -> Result<Self, WorkspaceSessionWriterError> {
        Self::start(move || WorkspaceSessionStore::open_writer(&root, owner))
    }

    fn start(
        open: impl FnOnce() -> Result<WorkspaceSessionStore, WorkspaceSessionError> + Send + 'static,
    ) -> Result<Self, WorkspaceSessionWriterError> {
        Worker::start(open, |store, bundle: &Bundle| {
            store.commit_bundle(
                bundle.snapshot.expected_revision,
                &bundle.catalog,
                &bundle.snapshot.payload,
            )
        })
        .map(Self)
        .map_err(Into::into)
    }

    /// Admit one owned bundle: at most 128 names of up to 4096 UTF-8 bytes
    /// and one payload of at most 8 MiB. The catalog is copied after bounded
    /// validation; subsequent caller edits cannot alter the accepted request.
    /// CAS, issued-key and transaction outcomes are returned by poll/shutdown.
    pub fn try_commit_bundle(
        &mut self,
        expected_revision: i64,
        catalog: &[WorkspaceCatalogEntry],
        payload: Arc<[u8]>,
    ) -> Result<(), WorkspaceSessionWriterError> {
        self.0
            .submit(|| {
                let snapshot = Commit::new(expected_revision, payload)?;
                validate_catalog(catalog)?;
                Ok(Bundle {
                    catalog: catalog.to_vec(),
                    snapshot,
                })
            })
            .map_err(Into::into)
    }

    /// Observe the sole result once; no implicit retry or coalescing.
    pub fn try_take_commit(&mut self) -> Result<Option<i64>, WorkspaceSessionWriterError> {
        self.0.try_take_commit().map_err(Into::into)
    }

    /// Finish admitted work, release the lock, and return its unobserved result.
    pub fn shutdown(self) -> Result<Option<i64>, WorkspaceSessionWriterError> {
        self.0.shutdown().map_err(Into::into)
    }
}
