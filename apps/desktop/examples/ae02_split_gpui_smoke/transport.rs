//! Theme selection and transport facade for the AE02 demo.
#[path = "../../src/engine_session/split_launch.rs"]
mod split_launch;
#[path = "../../src/engine_session/split_session.rs"]
mod split_session;

use super::RunMode;
use std::{
    io,
    path::Path,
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

fn launch_theme(mode: RunMode) -> &'static str {
    match mode {
        RunMode::Manual => "light-lavender",
        // The fixed pixel checks use the built-in pages' base light tokens.
        RunMode::Check => "light",
    }
}

impl Transport {
    pub(super) fn launch(path: &Path, mode: RunMode) -> io::Result<Self> {
        let SplitSession {
            client,
            notices,
            joined,
        } = split_launch::launch(path, launch_theme(mode), SESSION)?;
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
    use std::ffi::OsString;

    #[test]
    fn native_check_uses_base_fixture_theme_but_manual_keeps_lavender() {
        for (args, theme) in [
            (&["--check", "trusted host"][..], "light"),
            (&["trusted host"][..], "light-lavender"),
        ] {
            let (mode, path) = crate::options(args.iter().copied().map(OsString::from)).unwrap();
            assert_eq!(path, Path::new("trusted host"));
            assert_eq!(launch_theme(mode), theme);
        }
    }
}
