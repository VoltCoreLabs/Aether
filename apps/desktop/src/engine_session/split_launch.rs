//! Launch a deliberately supplied local AE02 feature host.
//! The caller owns the launch choice; SplitSession owns the child after spawn.
use super::split_session::SplitSession;
use render_bridge::split::SessionId;
use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(crate) fn launch(path: &Path, theme: &str, session: SessionId) -> io::Result<SplitSession> {
    let executable = local_executable(path)?;
    SplitSession::attach(host_command(&executable, theme).spawn()?, session)
}

fn local_executable(path: &Path) -> io::Result<PathBuf> {
    // No PATH search, default engine launcher, build fallback or AE01 probing.
    let executable = path.canonicalize()?;
    if !executable.is_file() {
        return Err(io::Error::other("expected the built local AE02 executable"));
    }
    #[cfg(windows)]
    for name in ["libEGL.dll", "libGLESv2.dll"] {
        let dll = executable.with_file_name(name).metadata()?;
        if !dll.is_file() || dll.len() == 0 {
            return Err(io::Error::other("missing adjacent AE02 ANGLE DLL"));
        }
    }
    Ok(executable)
}

fn host_command(executable: &Path, theme: &str) -> Command {
    let mut command = Command::new(executable);
    command
        .args(["--stream", "--split-v2"])
        .env_remove("AETHER_GPU")
        .env("AETHER_THEME", theme)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn command_has_only_the_explicit_program_and_ae02_args() {
        let path = Path::new("directory with spaces").join("trusted host");
        let command = host_command(&path, "light");
        assert_eq!(command.get_program(), path.as_os_str());
        assert!(
            command
                .get_args()
                .eq(["--stream", "--split-v2"].map(OsStr::new))
        );
        let env = |key: &str| {
            command
                .get_envs()
                .find_map(|(name, value)| (name == key).then_some(value))
        };
        assert_eq!(env("AETHER_THEME"), Some(Some(OsStr::new("light"))));
        assert_eq!(env("AETHER_GPU"), Some(None));
    }

    #[test]
    fn directory_is_not_a_host() {
        let err = local_executable(&std::env::temp_dir()).unwrap_err();
        assert_eq!(err.to_string(), "expected the built local AE02 executable");
    }

    #[cfg(windows)]
    #[test]
    fn windows_requires_both_nonempty_dlls_next_to_the_explicit_host() {
        use std::{fs, time::SystemTime};

        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("aether-ae02-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let host = dir.join("fixture.exe");
        let egl = dir.join("libEGL.dll");
        let gles = dir.join("libGLESv2.dll");
        fs::write(&host, b"not launched").unwrap();
        fs::write(&egl, b"fixture").unwrap();
        let missing = local_executable(&host);
        fs::write(&gles, b"").unwrap();
        let empty = local_executable(&host);
        fs::write(&gles, b"fixture").unwrap();
        let complete = local_executable(&host);
        let expected = host.canonicalize().unwrap();
        for path in [&gles, &egl, &host] {
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(dir).unwrap();
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(
            empty.unwrap_err().to_string(),
            "missing adjacent AE02 ANGLE DLL"
        );
        assert_eq!(complete.unwrap(), expected);
    }
}
