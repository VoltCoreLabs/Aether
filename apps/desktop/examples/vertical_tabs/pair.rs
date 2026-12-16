//! Adapter for the existing test-only, loopback-only local_views_gpui_fixture.
use async_channel::{Receiver, Sender, bounded};
use browser_domain::presentation::{Activation, FrameStamp};
use render_bridge::{Packet, handshake, read_packet};
use std::io::{self, BufReader, Write};
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread::{self, JoinHandle};

pub(super) type Frame = (FrameStamp, image::RgbaImage);

pub(super) struct Pair {
    pub requests: Sender<Activation>,
    pub frames: Receiver<Frame>,
    worker: JoinHandle<io::Result<()>>,
}

impl Pair {
    pub fn start(binary: PathBuf) -> Self {
        let (requests, receive) = bounded(1);
        let (output, frames) = bounded(1);
        let worker = thread::spawn(move || {
            let mut child = Command::new(binary)
                .env_remove("AETHER_GPU")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let result = exchange(
                child.stdin.take().unwrap(),
                BufReader::new(child.stdout.take().unwrap()),
                receive,
                output,
            );
            // exchange drops stdin on every return path, signalling EOF to Servo.
            let status = child.wait()?;
            result?;
            if !status.success() {
                return Err(io::Error::other(format!("local pair exited with {status}")));
            }
            Ok(())
        });
        Self {
            requests,
            frames,
            worker,
        }
    }

    pub fn shutdown(self) -> io::Result<()> {
        self.requests.close();
        self.frames.close();
        self.worker
            .join()
            .map_err(|_| io::Error::other("local pair worker panicked"))?
    }
}

fn exchange(
    mut input: impl Write,
    mut reader: impl io::BufRead,
    requests: Receiver<Activation>,
    frames: Sender<Frame>,
) -> io::Result<()> {
    handshake(&mut reader)?;
    while let Ok(activation) = requests.recv_blocking() {
        let (command, ack) = match activation.binding().tab().get() {
            1 => (b'A', "PAIR=A"),
            2 => (b'B', "PAIR=B"),
            _ => return Err(io::Error::other("not a fixture tab")),
        };
        input.write_all(&[command])?;
        input.flush()?;
        if !matches!(read_packet(&mut reader)?, Packet::Event(value) if value == ack) {
            return Err(io::Error::other("wrong local view acknowledgment"));
        }
        let Packet::Frame {
            width: 320,
            height: 180,
            rgba,
        } = read_packet(&mut reader)?
        else {
            return Err(io::Error::other("expected a local 320x180 frame"));
        };
        // One frame per activation, never tagged with the UI's later selection.
        let stamp = activation.stamp(NonZeroU64::MIN);
        let picture = image::RgbaImage::from_raw(320, 180, rgba)
            .ok_or_else(|| io::Error::other("bad frame size"))?;
        if frames.send_blocking((stamp, picture)).is_err() {
            break;
        }
    }
    Ok(())
}
