//! Model-side provenance for already issued workspace keys, not a catalog
//! generator or persisted registry. A key is single-use within its persistent
//! profile in this runtime (including trusted event replay).

use std::num::NonZeroU128;

use super::{
    BrowserError, BrowserEvent, BrowserState, Profile, ProfileId, ProfileMode, Workspace,
    WorkspaceId, normalized_name, profile_catalog::ProfileBindings,
    profile_storage_id::ProfileStorageId,
};

type IssuedAnchor = (ProfileStorageId, NonZeroU128);

impl BrowserState {
    /// Create a workspace with a key already issued by the caller's trusted
    /// catalog. The supplied persistent owner must match this live regular
    /// profile. This does not generate keys or authorize persistent I/O.
    pub fn create_catalog_workspace(
        &mut self,
        bindings: &ProfileBindings,
        profile_id: ProfileId,
        id: WorkspaceId,
        name: String,
        issued_anchor: (ProfileStorageId, NonZeroU128),
    ) -> Result<BrowserEvent, BrowserError> {
        let owner = bindings
            .storage_id_in(self, profile_id)
            .ok_or(BrowserError::WorkspaceBindingUnverified)?;
        if owner != issued_anchor.0 {
            return Err(BrowserError::WorkspaceStorageMismatch);
        }
        let event = BrowserEvent::CatalogWorkspaceCreated {
            id,
            profile_id,
            name,
            issued_anchor,
        };
        self.reduce(event.clone())?;
        Ok(event)
    }

    /// Inspect anchor metadata only for an exact live bound workspace. A replay
    /// can recreate metadata but cannot inherit the source runtime's binding.
    pub fn workspace_catalog_anchor(
        &self,
        bindings: &ProfileBindings,
        profile_id: ProfileId,
        id: WorkspaceId,
    ) -> Result<Option<(ProfileStorageId, NonZeroU128)>, BrowserError> {
        let owner = bindings
            .storage_id_in(self, profile_id)
            .ok_or(BrowserError::WorkspaceBindingUnverified)?;
        let workspace = self.workspace(id).ok_or(BrowserError::WorkspaceNotFound)?;
        if workspace.profile_id() != profile_id {
            return Err(BrowserError::WorkspaceProfileMismatch);
        }
        if self
            .profile(profile_id)
            .and_then(|p| p.workspace_catalog_owner)
            .is_some_and(|claimed| claimed != owner)
        {
            return Err(BrowserError::WorkspaceStorageMismatch);
        }
        Ok(workspace.issued_anchor)
    }

    pub(super) fn apply_workspace_created(
        &mut self,
        id: WorkspaceId,
        profile_id: ProfileId,
        name: String,
        issued_anchor: Option<IssuedAnchor>,
    ) -> Result<(), BrowserError> {
        if self.workspaces.contains_key(&id) || self.retired_workspaces.contains(&id) {
            return Err(BrowserError::DuplicateWorkspaceId);
        }
        let profile = self
            .profile(profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        let name = normalized_name(name)?;
        if let Some(anchor) = issued_anchor {
            self.validate_workspace_anchor(profile, anchor)?;
        }

        let profile = self
            .profiles
            .get_mut(&profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        if let Some((owner, _)) = issued_anchor {
            profile.workspace_catalog_owner = Some(owner);
        }
        profile.workspace_ids.push(id);
        self.workspaces.insert(
            id,
            Workspace {
                id,
                profile_id,
                name,
                issued_anchor,
            },
        );
        Ok(())
    }

    fn validate_workspace_anchor(
        &self,
        profile: &Profile,
        anchor: IssuedAnchor,
    ) -> Result<(), BrowserError> {
        if profile.mode() != ProfileMode::Regular {
            return Err(BrowserError::PrivateProfile);
        }
        if profile
            .workspace_catalog_owner
            .is_some_and(|owner| owner != anchor.0)
            || self.profiles.values().any(|other| {
                other.id() != profile.id() && other.workspace_catalog_owner == Some(anchor.0)
            })
        {
            return Err(BrowserError::WorkspaceStorageMismatch);
        }
        if self.retired_workspace_anchors.contains(&anchor) {
            return Err(BrowserError::WorkspaceAnchorRetired);
        }
        if profile.workspace_ids().iter().any(|&id| {
            self.workspace(id)
                .is_some_and(|workspace| workspace.issued_anchor == Some(anchor))
        }) {
            return Err(BrowserError::WorkspaceAnchorInUse);
        }
        Ok(())
    }
}
