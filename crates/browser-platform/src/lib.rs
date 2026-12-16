//! Platform policy for local browser integration.

mod profile_paths;
mod roots;

pub use profile_paths::{ProfilePathError, ProfilePaths};
pub use roots::{AppRoots, PlatformRoots, RootError, RootSource};
