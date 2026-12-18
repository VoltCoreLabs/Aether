//! In-memory session capture and restoration by explicit storage identity.

use super::{ProfileLayout, RestoreLayoutError};
use crate::{
    BrowserError, BrowserState, ProfileId, profile_catalog::ProfileBindings,
    profile_storage_id::ProfileStorageId,
};

/// An owned in-memory layout associated with a verified storage identity.
/// This is not a storage format, a live binding or permission to access files.
#[derive(Clone, Debug)]
pub struct BoundProfileLayout {
    storage_id: ProfileStorageId,
    layout: ProfileLayout,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundLayoutError {
    /// No binding for this regular profile opening in the supplied state.
    UnverifiedBinding,
    /// The target binding refers to a different persistent identity.
    DifferentStorage,
    Capture(BrowserError),
    Restore(RestoreLayoutError),
}

impl BrowserState {
    /// Capture the full metadata while the selected regular profile is
    /// verified by the supplied bindings. Use the latest bindings for this
    /// state, not numeric IDs or bindings from another model.
    pub fn capture_bound_profile_layout(
        &self,
        bindings: &ProfileBindings,
        profile_id: ProfileId,
    ) -> Result<BoundProfileLayout, BoundLayoutError> {
        let storage_id = bindings
            .storage_id_in(self, profile_id)
            .ok_or(BoundLayoutError::UnverifiedBinding)?;
        let layout = self
            .profile_layout(profile_id)
            .map_err(BoundLayoutError::Capture)?;
        Ok(BoundProfileLayout { storage_id, layout })
    }

    /// Encode a bounded v1 payload for the exact live regular profile.
    /// Every current workspace, including an empty one, must have a key
    /// already issued for this owner by its workspace catalog. Keys come from
    /// the model, never a caller-supplied mapping, the label or the live ID.
    pub fn encode_session_v1(
        &self,
        bindings: &ProfileBindings,
        profile_id: ProfileId,
    ) -> Result<Vec<u8>, super::codec::CodecError> {
        use super::codec::{self, CodecError};

        let storage_id = bindings
            .storage_id_in(self, profile_id)
            .ok_or(CodecError::Binding(BoundLayoutError::UnverifiedBinding))?;
        let anchors = codec::preflight(self, bindings, profile_id, storage_id)?;
        let layout = self
            .profile_layout(profile_id)
            .map_err(|error| CodecError::Binding(BoundLayoutError::Capture(error)))?;
        codec::encode_layout(&layout, storage_id, &anchors)
    }

    /// Restore the full layout into the explicitly selected regular profile,
    /// using the latest bindings for this state. Its storage identity must
    /// match the capture even when the live profile ID has changed.
    ///
    /// The target must already own the same workspace IDs and have no open
    /// windows. Window and tab IDs are not renumbered; conflicts are rejected
    /// atomically by [`Self::restore_profile_snapshot`]. No engine views or
    /// files are opened and no persistent data is read.
    pub fn restore_bound_profile_layout(
        &mut self,
        bindings: &ProfileBindings,
        profile_id: ProfileId,
        snapshot: &BoundProfileLayout,
    ) -> Result<(), BoundLayoutError> {
        let storage_id = bindings
            .storage_id_in(self, profile_id)
            .ok_or(BoundLayoutError::UnverifiedBinding)?;
        if storage_id != snapshot.storage_id {
            return Err(BoundLayoutError::DifferentStorage);
        }

        // Only the root owner changes. Delegate the complete nested layout
        // to the existing profile, workspace, window and tab guards.
        let mut layout = snapshot.layout.clone();
        layout.profile_id = profile_id;
        self.restore_profile_snapshot(profile_id, &layout)
            .map_err(BoundLayoutError::Restore)
    }
}
