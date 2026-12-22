//! Local browser storage primitives.

mod profile_writer;
mod session_snapshot;
mod session_worker;

pub use profile_writer::{ProfileWriteError, ProfileWriteGuard};
pub use session_snapshot::workspace_v2::{
    WorkspaceCatalogEntry, WorkspaceSession, WorkspaceSessionError, WorkspaceSessionStore,
};
pub use session_snapshot::{MAX_SESSION_PAYLOAD, SessionSnapshot, SessionStore, SessionStoreError};
pub use session_worker::{
    SessionWriter, SessionWriterError, WorkspaceSessionWriter, WorkspaceSessionWriterError,
};
