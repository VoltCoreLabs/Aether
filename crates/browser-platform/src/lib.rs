//! Platform policy for local browser integration.

mod profile_paths;
mod roots;
mod workspace_restore;

pub use profile_paths::{ProfilePathError, ProfilePaths};
pub use roots::{AppRoots, PlatformRoots, RootError, RootSource};
pub use workspace_restore::WorkspaceRestoreError;
