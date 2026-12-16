//! Own the engine child and keep its stop receipt separate from packet EOF.

use render_bridge::{Packet, control::Control};
use std::io::{BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::{thread, time::Duration};

pub(super) enum StopReceipt {
    NeverStarted,
    Reaped,
    NotReaped,
}

pub(super) struct EngineSession {
    pub(super) commands: SyncSender<Control>,
    pub(super) packets: async_channel::Receiver<Packet>,
    pub(super) stopped: async_channel::Receiver<StopReceipt>,
}

impl EngineSession {
    pub(super) fn spawn(engine_host: PathBuf) -> Self {
        let (packet_tx, packets) = async_channel::bounded(2);
        let (commands, command_rx) = mpsc::sync_channel(128);
        let (stop_tx, stopped) = async_channel::bounded(1);
        thread::spawn(move || {
            let receipt = run_owned_host(engine_host, packet_tx, command_rx);
            let _ = stop_tx.try_send(receipt);
        });
        Self {
            commands,
            packets,
            stopped,
        }
    }
}

fn run_owned_host(
    engine_host: PathBuf,
    packets: async_channel::Sender<Packet>,
    commands: Receiver<Control>,
) -> StopReceipt {
    let Ok(mut child) = Command::new(engine_host)
        .arg("--stream")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    else {
        return StopReceipt::NeverStarted;
    };
    let mut reader = BufReader::new(child.stdout.take().expect("piped engine stdout"));
    thread::spawn(move || {
        if render_bridge::handshake(&mut reader).is_ok() {
            while let Ok(packet) = render_bridge::read_packet(&mut reader) {
                if packets.send_blocking(packet).is_err() {
                    break;
                }
            }
        }
    });

    let mut stdin = child.stdin.take().expect("piped engine stdin");
    while let Ok(command) = commands.recv() {
        let Ok(bytes) = command.encode() else { break };
        if stdin.write_all(&bytes).is_err() {
            break;
        }
    }
    drop(stdin);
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
