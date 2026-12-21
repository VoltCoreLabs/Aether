//! Local browser storage primitives.

mod profile_writer;
mod session_snapshot;

pub use profile_writer::{ProfileWriteError, ProfileWriteGuard};
pub use session_snapshot::{MAX_SESSION_PAYLOAD, SessionSnapshot, SessionStore, SessionStoreError};
