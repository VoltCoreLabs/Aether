use std::{
    error::Error,
    fmt,
    path::{Path, PathBuf},
};

use browser_domain::{
    BrowserState, ProfileId, profile_catalog::ProfileBindings, profile_storage_id::ProfileStorageId,
};

use super::AppRoots;

/// Lexical paths under one persistent profile's data directory.
///
/// Only an explicit binding can select the root. Paths do not imply that
/// storage exists, is locked or is safe to open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfilePaths {
    root: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfilePathError {
    UnboundProfile,
    RelativeDataRoot,
}

impl fmt::Display for ProfilePathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnboundProfile => "profile has no persistent storage binding",
            Self::RelativeDataRoot => "profile data root must be absolute",
        })
    }
}

impl Error for ProfilePathError {}

impl AppRoots {
    /// Compute paths from a stored numeric association.
    ///
    /// This does not verify that the binding belongs to a current live model.
    /// Use [`Self::verified_profile_paths`] when selecting a live profile.
    /// This is a lexical calculation, not permission to access storage.
    pub fn bound_profile_paths(
        &self,
        bindings: &ProfileBindings,
        profile: ProfileId,
    ) -> Result<ProfilePaths, ProfilePathError> {
        let id = bindings
            .storage_id(profile)
            .ok_or(ProfilePathError::UnboundProfile)?;
        self.paths_for_storage(id)
    }

    /// Compute paths only for a verified current regular profile opening.
    ///
    /// The caller supplies trusted roots and the current binding snapshot.
    /// Missing, private or unrelated openings are treated as unbound. No
    /// alternate profile or root is substituted. This does not access the
    /// filesystem, read the environment or authorize opening anything.
    pub fn verified_profile_paths(
        &self,
        state: &BrowserState,
        bindings: &ProfileBindings,
        profile: ProfileId,
    ) -> Result<ProfilePaths, ProfilePathError> {
        self.verified_profile_root(state, bindings, profile)
            .map(|(_, paths)| paths)
    }

    pub(super) fn verified_profile_root(
        &self,
        state: &BrowserState,
        bindings: &ProfileBindings,
        profile: ProfileId,
    ) -> Result<(ProfileStorageId, ProfilePaths), ProfilePathError> {
        let id = bindings
            .storage_id_in(state, profile)
            .ok_or(ProfilePathError::UnboundProfile)?;
        Ok((id, self.paths_for_storage(id)?))
    }

    fn paths_for_storage(&self, id: ProfileStorageId) -> Result<ProfilePaths, ProfilePathError> {
        let root = self
            .profile_data_dir(id)
            .ok_or(ProfilePathError::RelativeDataRoot)?;
        Ok(ProfilePaths { root })
    }
}

impl ProfilePaths {
    /// The profile's UUID directory, not the application data root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("browser.sqlite")
    }

    pub fn sessions(&self) -> PathBuf {
        self.root.join("sessions")
    }

    pub fn engine_data(&self) -> PathBuf {
        self.root.join("engine-data")
    }
}
