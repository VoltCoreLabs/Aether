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

use crate::{MAX_SESSION_PAYLOAD, SessionStore, SessionStoreError};

#[derive(Debug)]
pub enum SessionWriterError {
    Spawn(io::Error),
    Storage(SessionStoreError),
    CommitPending,
    /// The worker stopped without confirming the outcome. Read the store before retrying.
    WorkerStopped,
}

impl fmt::Display for SessionWriterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Spawn(_) => f.write_str("could not start the session writer"),
            Self::Storage(error) => fmt::Display::fmt(error, f),
            Self::CommitPending => f.write_str("the previous session commit result is pending"),
            Self::WorkerStopped => f.write_str("the session writer stopped unexpectedly"),
        }
    }
}

impl std::error::Error for SessionWriterError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Spawn(error) => Some(error),
            Self::Storage(error) => Some(error),
            Self::CommitPending | Self::WorkerStopped => None,
        }
    }
}

struct Commit {
    expected_revision: i64,
    payload: Arc<[u8]>,
}

type CommitResult = Result<i64, SessionStoreError>;

/// Owns one worker with the SQLite connection and the cooperating profile lock.
///
/// The caller is responsible for a trusted, already provisioned profile
/// directory and a verified regular profile owner, as with [SessionStore].
/// Starting, shutting down, and dropping may wait for storage operations;
/// perform them on a control thread, not in UI callbacks. Submitting a commit
/// and polling its result never wait for the worker. A worker accepts just one
/// request until its outcome is observed, including at most 8 MiB of payload.
pub struct SessionWriter {
    commands: Option<SyncSender<Commit>>,
    results: Receiver<CommitResult>,
    worker: Option<JoinHandle<()>>,
    pending: bool,
}

impl SessionWriter {
    /// Explicitly create a new store; wait for success or a typed startup error.
    pub fn create_new(root: PathBuf, owner: NonZeroU128) -> Result<Self, SessionWriterError> {
        Self::start(move || SessionStore::create_new(&root, owner))
    }

    /// Open an existing store without creating or migrating it; wait for startup.
    pub fn open_writer(root: PathBuf, owner: NonZeroU128) -> Result<Self, SessionWriterError> {
        Self::start(move || SessionStore::open_writer(&root, owner))
    }

    fn start(
        open: impl FnOnce() -> Result<SessionStore, SessionStoreError> + Send + 'static,
    ) -> Result<Self, SessionWriterError> {
        let (startup, started) = sync_channel(1);
        let (commands, requests) = sync_channel::<Commit>(1);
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
                    let result = store.commit_latest(request.expected_revision, &request.payload);
                    drop(request);
                    if replies.send(result).is_err() {
                        return;
                    }
                }
            })
            .map_err(SessionWriterError::Spawn)?;
        let mut writer = Self {
            commands: Some(commands),
            results,
            worker: Some(worker),
            pending: false,
        };
        match started.recv() {
            Ok(Ok(())) => Ok(writer),
            Ok(Err(error)) => Err(SessionWriterError::Storage(error)),
            Err(_) => {
                writer.join_worker()?;
                Err(SessionWriterError::WorkerStopped)
            }
        }
    }

    /// Admit a revision-checked commit without waiting. A second request is
    /// rejected, not coalesced or retried. Success means admission, not durable
    /// publication. Use a cloned [Arc] if retaining the bytes for a later retry.
    pub fn try_commit(
        &mut self,
        expected_revision: i64,
        payload: Arc<[u8]>,
    ) -> Result<(), SessionWriterError> {
        if self.pending {
            return Err(SessionWriterError::CommitPending);
        }
        if payload.len() > MAX_SESSION_PAYLOAD {
            return Err(SessionWriterError::Storage(
                SessionStoreError::SnapshotTooLarge,
            ));
        }
        let commands = self
            .commands
            .as_ref()
            .ok_or(SessionWriterError::WorkerStopped)?;
        let request = Commit {
            expected_revision,
            payload,
        };
        match commands.try_send(request) {
            Ok(()) => {
                self.pending = true;
                Ok(())
            }
            Err(TrySendError::Full(_)) => Err(SessionWriterError::CommitPending),
            Err(TrySendError::Disconnected(_)) => Err(SessionWriterError::WorkerStopped),
        }
    }

    /// Poll the single commit result. None means no result is ready.
    /// A reported storage error also consumes the result slot.
    pub fn try_take_commit(&mut self) -> Result<Option<i64>, SessionWriterError> {
        if !self.pending {
            return Ok(None);
        }
        match self.results.try_recv() {
            Ok(result) => {
                self.pending = false;
                result.map(Some).map_err(SessionWriterError::Storage)
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(SessionWriterError::WorkerStopped),
        }
    }

    /// Stop admission, finish any admitted work and join the owning worker.
    /// Returns an unobserved commit's actual result (or None if none).
    pub fn shutdown(mut self) -> Result<Option<i64>, SessionWriterError> {
        self.join_worker()?;
        self.try_take_commit()
    }

    fn join_worker(&mut self) -> Result<(), SessionWriterError> {
        drop(self.commands.take());
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| SessionWriterError::WorkerStopped)?;
        }
        Ok(())
    }
}

impl Drop for SessionWriter {
    fn drop(&mut self) {
        // A single outstanding result always fits, even when no caller polls.
        // Dropping waits for admitted work but discards the unobserved outcome.
        let _ = self.join_worker();
    }
}
