//! Explicit cold restore of a verified regular profile's existing V2 bundle.
use std::{error::Error, fmt, num::NonZeroU128};

use browser_domain::{
    BrowserState, ProfileId,
    profile_catalog::ProfileBindings,
    session::{
        SessionV1RestoreError,
        codec::{CodecError, WorkspaceAnchor, decode_session_v1},
    },
};
use browser_storage::{WorkspaceSessionError, WorkspaceSessionStore};

use crate::{AppRoots, ProfilePathError};

#[derive(Debug)]
pub enum WorkspaceRestoreError {
    Profile(ProfilePathError),
    Storage(WorkspaceSessionError),
    Payload(CodecError),
    CatalogMismatch,
    Restore(SessionV1RestoreError),
}

impl fmt::Display for WorkspaceRestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Profile(_) => "could not select verified profile paths",
            Self::Storage(_) => "could not read the existing workspace bundle",
            Self::Payload(_) => "invalid session payload for this profile",
            Self::CatalogMismatch => "workspace catalog does not match the ordered session keys",
            Self::Restore(_) => "the live profile cannot accept this session",
        })
    }
}

impl Error for WorkspaceRestoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Profile(e) => Some(e),
            Self::Storage(e) => Some(e),
            _ => None,
        }
    }
}

impl AppRoots {
    /// Restore metadata from the existing V2 store for a live regular profile.
    /// The caller provides trusted roots, the current bindings and a cold
    /// target already provisioned with the workspace keys. Run on a control
    /// thread: the bounded read and decode are synchronous.
    ///
    /// The profile must match before any file access. One SQLite read
    /// transaction supplies both the catalog and payload; every key must
    /// match in order. Names are labels, not identity, and are not imported.
    /// Only the domain reducer mutates the target, atomically and last.
    ///
    /// An initialized empty V2 store returns None; a missing file is an
    /// error. No profile provisioning, migration, repair, engine startup,
    /// directory creation, or lookup using a URL/label occurs here.
    pub fn restore_workspace_session(
        &self,
        state: &mut BrowserState,
        bindings: &ProfileBindings,
        profile: ProfileId,
    ) -> Result<Option<i64>, WorkspaceRestoreError> {
        let (id, paths) = self
            .verified_profile_root(state, bindings, profile)
            .map_err(WorkspaceRestoreError::Profile)?;
        // ProfileStorageId is nonzero by construction.
        let owner = NonZeroU128::new(id.uuid_bits()).expect("validated nonzero profile identity");
        let bundle = WorkspaceSessionStore::read_existing(paths.root(), owner)
            .map_err(WorkspaceRestoreError::Storage)?;
        let Some(snapshot) = bundle.snapshot() else {
            return Ok(None);
        };
        let session =
            decode_session_v1(snapshot.payload(), id).map_err(WorkspaceRestoreError::Payload)?;
        let stored_keys = bundle
            .catalog()
            .iter()
            .map(|row| WorkspaceAnchor::new(row.key.get()));
        let payload_keys = session.workspaces().iter().map(|space| Some(space.anchor));
        if !stored_keys.eq(payload_keys) {
            return Err(WorkspaceRestoreError::CatalogMismatch);
        }
        state
            .restore_session_v1(bindings, profile, &session)
            .map_err(WorkspaceRestoreError::Restore)?;
        Ok(Some(snapshot.revision()))
    }
}
