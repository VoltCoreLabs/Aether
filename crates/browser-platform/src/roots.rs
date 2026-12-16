use std::{
    error::Error,
    fmt,
    path::{Path, PathBuf},
};

use browser_domain::profile_storage_id::ProfileStorageId;

/// Directory inputs supplied by the caller for the target platform.
///
/// Path syntax is interpreted by `std::path` on the compiling platform, not
/// translated from another OS. The caller selects trusted input paths.
#[derive(Clone, Copy, Debug)]
pub enum PlatformRoots<'a> {
    /// An unset, empty, or relative XDG value falls back to the supplied home.
    Linux {
        home: Option<&'a Path>,
        data_home: Option<&'a Path>,
        config_home: Option<&'a Path>,
        cache_home: Option<&'a Path>,
    },
    MacOs {
        home: Option<&'a Path>,
    },
    Windows {
        local_app_data: Option<&'a Path>,
    },
}

/// Absolute application roots. A platform may share its data and config root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppRoots {
    pub data: PathBuf,
    pub config: PathBuf,
    pub cache: PathBuf,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RootSource {
    Home,
    LocalAppData,
}

impl fmt::Display for RootSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Home => "home directory",
            Self::LocalAppData => "LocalAppData",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RootError {
    Missing(RootSource),
    Relative(RootSource),
}

impl fmt::Display for RootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(source) => write!(f, "missing {source}"),
            Self::Relative(source) => write!(f, "{source} must be absolute"),
        }
    }
}

impl Error for RootError {}

impl AppRoots {
    /// Compute `data/profiles/<uuid>` for a persistent profile identity.
    ///
    /// The caller supplies a trusted data root. A non-absolute data root
    /// returns `None`. This does not resolve symlinks or access the filesystem.
    pub fn profile_data_dir(&self, id: ProfileStorageId) -> Option<PathBuf> {
        self.data
            .is_absolute()
            .then(|| self.data.join("profiles").join(id.to_string()))
    }

    /// Resolve paths lexically, without reading the environment or filesystem.
    /// No fallback to a working directory is allowed.
    pub fn resolve(inputs: PlatformRoots<'_>) -> Result<Self, RootError> {
        match inputs {
            PlatformRoots::Linux {
                home,
                data_home,
                config_home,
                cache_home,
            } => Ok(Self {
                data: xdg_root(data_home, home, ".local/share")?,
                config: xdg_root(config_home, home, ".config")?,
                cache: xdg_root(cache_home, home, ".cache")?,
            }),
            PlatformRoots::MacOs { home } => {
                let library = absolute_base(home, RootSource::Home)?.join("Library");
                let data = library.join("Application Support").join("Aether");
                Ok(Self {
                    config: data.clone(),
                    data,
                    cache: library.join("Caches").join("Aether"),
                })
            }
            PlatformRoots::Windows { local_app_data } => {
                let data = absolute_base(local_app_data, RootSource::LocalAppData)?.join("Aether");
                Ok(Self {
                    config: data.clone(),
                    cache: data.join("cache"),
                    data,
                })
            }
        }
    }
}

fn absolute_base(input: Option<&Path>, source: RootSource) -> Result<&Path, RootError> {
    let path = input
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or(RootError::Missing(source))?;
    path.is_absolute()
        .then_some(path)
        .ok_or(RootError::Relative(source))
}

fn xdg_root(
    input: Option<&Path>,
    home: Option<&Path>,
    fallback: &str,
) -> Result<PathBuf, RootError> {
    if let Some(base) = input.filter(|path| path.is_absolute()) {
        return Ok(base.join("aether"));
    }
    Ok(absolute_base(home, RootSource::Home)?
        .join(fallback)
        .join("aether"))
}
