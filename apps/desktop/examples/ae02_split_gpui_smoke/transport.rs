//! Local fixture launch and theme selection for the AE02 demo.
#[path = "../../src/engine_session/split_session.rs"]
mod split_session;

use super::RunMode;
use std::{
    io,
    path::Path,
    process::{Command as Process, Stdio},
    thread::{self, JoinHandle},
};

use async_channel::Receiver as AsyncReceiver;
use render_bridge::split::SessionId;
use split_session::{Shutdown, SplitSession};

pub(super) use split_session::{Client, HEIGHT, Notice, WIDTH, index, surface};
pub(super) const SESSION: SessionId = SessionId::new(1).unwrap();

pub(super) struct Transport {
    pub(super) client: Client,
    pub(super) notices: AsyncReceiver<Notice>,
    pub(super) joined: Join,
}

pub(super) struct Join(JoinHandle<Shutdown>);

impl Join {
    pub(super) fn join(self) -> thread::Result<io::Result<()>> {
        self.0.join().map(Shutdown::into_result)
    }
}

fn local_host_command(executable: &Path, mode: RunMode) -> Process {
    let theme = match mode {
        RunMode::Manual => "light-lavender",
        // The fixed pixel checks use the built-in pages' base light tokens.
        RunMode::Check => "light",
    };
    let mut command = Process::new(executable);
    command
        .args(["--stream", "--split-v2"])
        .env_remove("AETHER_GPU")
        .env("AETHER_THEME", theme)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

impl Transport {
    pub(super) fn launch(path: &Path, mode: RunMode) -> io::Result<Self> {
        // Only a deliberately supplied local binary: no PATH search, default
        // engine launcher, build fallback, AE01 probing, or external URL.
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
        let SplitSession {
            client,
            notices,
            joined,
        } = SplitSession::attach(local_host_command(&executable, mode).spawn()?, SESSION)?;
        Ok(Self {
            client,
            notices,
            joined: Join(joined),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::{OsStr, OsString};

    #[test]
    fn native_check_uses_base_fixture_theme_but_manual_keeps_lavender() {
        for (args, theme) in [
            (&["--check", "trusted host"][..], "light"),
            (&["trusted host"][..], "light-lavender"),
        ] {
            let (mode, path) = crate::options(args.iter().copied().map(OsString::from)).unwrap();
            let child = local_host_command(&path, mode);
            assert_eq!(child.get_program(), OsStr::new("trusted host"));
            assert!(
                child
                    .get_args()
                    .eq(["--stream", "--split-v2"].map(OsStr::new))
            );
            let env = |key: &str| {
                child
                    .get_envs()
                    .find_map(|(name, value)| (name == key).then_some(value))
            };
            assert_eq!(env("AETHER_THEME"), Some(Some(OsStr::new(theme))));
            assert_eq!(env("AETHER_GPU"), Some(None));
        }
    }
}
