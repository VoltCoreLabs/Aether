//! Own the engine child and keep its stop receipt separate from packet EOF.

use render_bridge::{
    Packet,
    control::{Control, PAGE_SCROLL_KEYS_ARG},
};
use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::{thread, time::Duration};

const READER_COMPLETION_BUDGET: Duration = Duration::from_secs(1);

#[derive(Clone)]
pub struct EngineLaunch {
    pub(crate) executable: PathBuf,
    pub(crate) report_history: bool,
}

impl From<PathBuf> for EngineLaunch {
    fn from(executable: PathBuf) -> Self {
        // Explicit overrides and fixtures keep compatibility with plain AE01.
        Self {
            executable,
            report_history: false,
        }
    }
}

impl EngineLaunch {
    pub(super) fn requests_page_scroll_keys(&self) -> bool {
        // Only the selected stock launch requests optional AE01 behavior.
        // Explicit overrides and fixtures enter through From<PathBuf>.
        self.report_history
    }
}

pub(super) enum StopReceipt {
    NeverStarted,
    Reaped,
    NotReaped,
}

/// Independent of the child receipt and of the packet channel's EOF.
pub(super) enum ReaderCompletion {
    /// The reader exited and released stdout and its packet sender.
    Stopped,
    /// No reader exit was confirmed within the independent cleanup bound.
    Unconfirmed,
}

pub(super) struct EngineSession {
    pub(super) commands: SyncSender<Control>,
    pub(super) packets: async_channel::Receiver<Packet>,
    pub(super) stopped: async_channel::Receiver<StopReceipt>,
}

impl EngineSession {
    pub(super) fn spawn(engine_host: impl Into<EngineLaunch>) -> Self {
        Self::spawn_with_reader_completion(engine_host, None)
    }

    pub(super) fn spawn_with_reader_completion(
        engine_host: impl Into<EngineLaunch>,
        reader_receipt: Option<async_channel::Sender<ReaderCompletion>>,
    ) -> Self {
        let engine_host = engine_host.into();
        let (packet_tx, packets) = async_channel::bounded(2);
        let (commands, command_rx) = mpsc::sync_channel(128);
        let (stop_tx, stopped) = async_channel::bounded(1);
        thread::spawn(move || {
            run_owned_host(engine_host, packet_tx, command_rx, stop_tx, reader_receipt)
        });
        Self {
            commands,
            packets,
            stopped,
        }
    }
}

fn host_command(engine_host: &EngineLaunch) -> Command {
    let mut command = Command::new(&engine_host.executable);
    command.arg("--stream");
    if engine_host.report_history {
        command.arg("--history-availability");
    }
    if engine_host.requests_page_scroll_keys() {
        command.arg(PAGE_SCROLL_KEYS_ARG);
    }
    command
}

fn run_owned_host(
    engine_host: EngineLaunch,
    packets: async_channel::Sender<Packet>,
    commands: Receiver<Control>,
    stopped: async_channel::Sender<StopReceipt>,
    reader_receipt: Option<async_channel::Sender<ReaderCompletion>>,
) {
    let Ok(mut child) = host_command(&engine_host)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    else {
        let _ = stopped.try_send(StopReceipt::NeverStarted);
        return;
    };
    let mut reader = BufReader::new(child.stdout.take().expect("piped engine stdout"));
    let (reader_completed, completed) = mpsc::sync_channel(1);
    let reader_thread = thread::spawn(move || {
        if render_bridge::handshake(&mut reader).is_ok() {
            while let Ok(packet) = render_bridge::read_packet(&mut reader) {
                if packets.send_blocking(packet).is_err() {
                    break;
                }
            }
        }
        drop(reader);
        drop(packets);
        let _ = reader_completed.try_send(());
    });

    let mut stdin = child.stdin.take().expect("piped engine stdin");
    while let Ok(command) = commands.recv() {
        let Ok(bytes) = command.encode() else { break };
        if stdin.write_all(&bytes).is_err() {
            break;
        }
    }
    drop(stdin);
    // Reaped continues to describe the original child, not the stdout reader.
    let _ = stopped.try_send(reap_child(child));
    drop(stopped);

    // Only join after the actual reader has released its pipes. A temporarily
    // slow packet consumer must not block cleanup or lose queued final packets.
    let reader_stopped =
        completed.recv_timeout(READER_COMPLETION_BUDGET).is_ok() && reader_thread.join().is_ok();
    if let Some(receipt) = reader_receipt {
        let _ = receipt.try_send(if reader_stopped {
            ReaderCompletion::Stopped
        } else {
            ReaderCompletion::Unconfirmed
        });
    }
}

fn reap_child(mut child: Child) -> StopReceipt {
    for _ in 0..50 {
        if let Ok(Some(_)) = child.try_wait() {
            return StopReceipt::Reaped;
        }
        thread::sleep(Duration::from_millis(20));
    }
    if child.kill().is_ok() && child.wait().is_ok() {
        return StopReceipt::Reaped;
    }
    if let Ok(Some(_)) = child.try_wait() {
        return StopReceipt::Reaped;
    }
    StopReceipt::NotReaped
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_selected_stock_launch_requests_optional_ae01_behavior() {
        use super::{EngineLaunch, host_command};
        use std::{ffi::OsStr, path::PathBuf};

        let path = PathBuf::from("trusted host");
        let override_or_fixture = EngineLaunch::from(path.clone());
        let ordinary_stock = EngineLaunch {
            executable: path,
            report_history: true,
        };
        let plain = host_command(&override_or_fixture);
        let stock = host_command(&ordinary_stock);
        assert_eq!(plain.get_program(), OsStr::new("trusted host"));
        assert_eq!(stock.get_program(), plain.get_program());
        assert_eq!(
            plain.get_args().collect::<Vec<_>>(),
            [OsStr::new("--stream")]
        );
        assert_eq!(
            stock.get_args().collect::<Vec<_>>(),
            [
                OsStr::new("--stream"),
                OsStr::new("--history-availability"),
                OsStr::new("--page-scroll-keys"),
            ]
        );
    }
}
