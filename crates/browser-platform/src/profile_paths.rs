use std::{
    error::Error,
    fmt,
    path::{Path, PathBuf},
};

use browser_domain::{ProfileId, profile_catalog::ProfileBindings};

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
    /// Resolve a live profile using the current model's validated bindings.
    ///
    /// The caller supplies trusted roots and the matching binding snapshot.
    /// No default profile, name or other root is substituted. This is purely
    /// lexical: it never reads the environment or accesses the filesystem.
    pub fn bound_profile_paths(
        &self,
        bindings: &ProfileBindings,
        profile: ProfileId,
    ) -> Result<ProfilePaths, ProfilePathError> {
        let id = bindings
            .storage_id(profile)
            .ok_or(ProfilePathError::UnboundProfile)?;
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
