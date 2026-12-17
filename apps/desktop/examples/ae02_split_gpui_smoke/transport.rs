//! Private transport for the fixed, local AE02 demo.
use super::RunMode;
use std::{
    io::{self, BufReader, Read, Write},
    num::NonZeroUsize,
    path::Path,
    process::{Child, Command as Process, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use async_channel::{Receiver as AsyncReceiver, Sender};
use render_bridge::split::{
    self, BindingGeneration, Command, Event, Extent, Frame, FrameCredits, FrameTag, HostPacket,
    Message, RoutedInput, SessionId, SizeGeneration, Slot, Surface, View,
};

pub(super) const WIDTH: u32 = 320;
pub(super) const HEIGHT: u32 = 180;
pub(super) const SESSION: SessionId = SessionId::new(1).unwrap();
const LANE_CAPACITY: usize = 16;
const HELLO_LIMIT: Duration = Duration::from_secs(20);
const HANDOFF_LIMIT: Duration = Duration::from_secs(5);
const EXIT_LIMIT: Duration = Duration::from_secs(5);

pub(super) fn index(slot: Slot) -> usize {
    match slot {
        Slot::A => 0,
        Slot::B => 1,
    }
}

pub(super) fn surface(slot: Slot) -> Surface {
    Surface {
        view: View {
            slot,
            generation: BindingGeneration::new(index(slot) as u64 + 1).unwrap(),
        },
        size: SizeGeneration::new(1).unwrap(),
    }
}

fn extent() -> Extent {
    Extent::new(WIDTH, HEIGHT).expect("fixed AE02 extent")
}

pub(super) enum Notice {
    Hello,
    Event(Message<Event>),
    Pixels(Lease),
}

pub(super) struct Lease {
    frame: Frame,
    release: SyncSender<()>,
}

impl Lease {
    // This receipt means the bounded wire buffer was moved into (or released
    // by) the consumer. It doesn't mean GPUI has painted the image yet.
    pub(super) fn transfer(
        self,
        use_frame: impl FnOnce(Frame) -> io::Result<()>,
    ) -> io::Result<()> {
        use_frame(self.frame)?;
        self.release.send(()).map_err(|_| closed())
    }
}

enum WriteRequest {
    Command(Command),
    Ack(FrameTag, SyncSender<()>),
    Click([RoutedInput; 3]),
}

enum Signal {
    Hello,
    Read(io::Result<()>),
    Wrote(io::Result<()>),
    Stop,
}

#[derive(Clone)]
pub(super) struct Client {
    commands: Sender<WriteRequest>,
    stopping: Arc<AtomicBool>,
    wake: SyncSender<Signal>,
}

impl Client {
    pub(super) fn send(&self, command: Command) -> io::Result<()> {
        if matches!(command, Command::FrameAck(_)) {
            return Err(io::Error::other("only the received lease can ACK a frame"));
        }
        if self.is_stopping() {
            return Err(closed());
        }
        enqueue(&self.commands, WriteRequest::Command(command))
    }

    pub(super) fn click(&self, inputs: [RoutedInput; 3]) -> io::Result<()> {
        if self.is_stopping() {
            return Err(closed());
        }
        // Already-confirmed press/release stay adjacent on the writer. There
        // is no staging queue for gestures waiting on a focus receipt.
        enqueue(&self.commands, WriteRequest::Click(inputs))
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    fn halt(&self) -> bool {
        let first = !self.stopping.swap(true, Ordering::AcqRel);
        self.commands.close();
        first
    }

    pub(super) fn stop(&self) {
        if self.halt() {
            let _ = self.wake.try_send(Signal::Stop);
        }
    }
}

fn enqueue<T>(sender: &Sender<T>, item: T) -> io::Result<()> {
    sender.try_send(item).map_err(|error| {
        if error.is_full() {
            io::Error::new(io::ErrorKind::WouldBlock, "AE02 bounded lane is full")
        } else {
            closed()
        }
    })
}

fn closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "AE02 channel closed")
}

fn timeout(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, what)
}

fn wait_receipt(rx: Receiver<()>, stopping: &AtomicBool, reason: &'static str) -> io::Result<()> {
    let deadline = Instant::now() + HANDOFF_LIMIT;
    while !stopping.load(Ordering::Acquire) {
        let wait = deadline.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            return Err(timeout(reason));
        }
        match rx.recv_timeout(wait.min(Duration::from_millis(100))) {
            Ok(()) => return Ok(()),
            Err(RecvTimeoutError::Disconnected) => return Err(closed()),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    Err(closed())
}

fn read_records(
    mut source: impl Read,
    notices: &Sender<Notice>,
    commands: &Sender<WriteRequest>,
    stopping: &AtomicBool,
    hello: impl FnOnce(),
) -> io::Result<()> {
    if split::read_hello(&mut source)? != SESSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected AE02 hello session",
        ));
    }
    hello();
    enqueue(notices, Notice::Hello)?;
    // The host may have A and B on its wire. This reader deliberately holds
    // at most one undelivered 320 × 180 RGBA allocation; each GUI slot then
    // retains only its independently transferred latest image.
    let bytes = NonZeroUsize::new(extent().rgba_bytes()).unwrap();
    let mut credits = FrameCredits::new(SESSION, bytes);
    while !stopping.load(Ordering::Acquire) {
        match split::read_host_packet(&mut source, &mut credits)? {
            Some(HostPacket::Event(event)) => enqueue(notices, Notice::Event(event))?,
            Some(HostPacket::Frame(frame)) => {
                let key = frame.key();
                let expected = surface(key.tag.surface.view.slot);
                if key.tag.surface != expected || frame.extent() != extent() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unexpected AE02 surface or extent",
                    ));
                }
                let (release, consumed) = mpsc::sync_channel(1);
                enqueue(notices, Notice::Pixels(Lease { frame, release }))?;
                wait_receipt(consumed, stopping, "AE02 frame wasn't transferred")?;

                // The reader alone creates one exact ACK per released lease.
                // Keep its local lease until the sole writer has sent the ACK.
                let (written, acknowledged) = mpsc::sync_channel(1);
                enqueue(commands, WriteRequest::Ack(key.tag, written))?;
                wait_receipt(acknowledged, stopping, "AE02 ACK wasn't written")?;
                if !credits.acknowledge(&Message {
                    session: key.session,
                    body: Command::FrameAck(key.tag),
                }) {
                    return Err(io::Error::other("AE02 ACK didn't match the held frame"));
                }
            }
            None => break,
        }
    }
    Ok(())
}

fn write_records(
    mut sink: impl Write,
    commands: AsyncReceiver<WriteRequest>,
    stopping: &AtomicBool,
) -> io::Result<()> {
    split::write_hello(&mut sink, SESSION)?;
    sink.flush()?;
    while !stopping.load(Ordering::Acquire) {
        let Ok(request) = commands.recv_blocking() else {
            break;
        };
        if stopping.load(Ordering::Acquire) {
            break;
        }
        let mut write = |body| {
            split::write_command(
                &mut sink,
                &Message {
                    session: SESSION,
                    body,
                },
            )
        };
        match request {
            WriteRequest::Command(command) => {
                write(command)?;
                sink.flush()?;
            }
            WriteRequest::Ack(tag, receipt) => {
                write(Command::FrameAck(tag))?;
                sink.flush()?;
                let _ = receipt.send(());
            }
            WriteRequest::Click(inputs) => {
                for input in inputs {
                    write(Command::Input(input))?;
                }
                sink.flush()?;
            }
        }
    }
    Ok(())
}

struct OwnedHost(Child);

impl OwnedHost {
    fn finish(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + EXIT_LIMIT;
        loop {
            if let Some(status) = self.0.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other(format!(
                        "owned AE02 host exited with {status}"
                    )))
                };
            }
            if Instant::now() >= deadline {
                // A race with orderly exit is harmless: wait still reaps it.
                let _ = self.0.kill();
                self.0.wait()?;
                return Err(timeout("owned AE02 host didn't exit after EOF"));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for OwnedHost {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn await_close(rx: Receiver<Signal>, client: &Client) -> io::Result<()> {
    let deadline = Instant::now() + HELLO_LIMIT;
    let mut started = false;
    loop {
        let signal = if started {
            rx.recv().map_err(|_| closed())?
        } else {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|error| match error {
                    RecvTimeoutError::Timeout => timeout("AE02 hello deadline expired"),
                    RecvTimeoutError::Disconnected => closed(),
                })?
        };
        match signal {
            Signal::Hello => started = true,
            Signal::Stop => return Ok(()),
            Signal::Read(result) | Signal::Wrote(result) => {
                return if client.is_stopping() { Ok(()) } else { result };
            }
        }
    }
}

pub(super) struct Transport {
    pub(super) client: Client,
    pub(super) notices: AsyncReceiver<Notice>,
    pub(super) joined: JoinHandle<io::Result<()>>,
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
        let mut host = OwnedHost(local_host_command(&executable, mode).spawn()?);
        let stdin = host.0.stdin.take().ok_or_else(closed)?;
        let stdout = host.0.stdout.take().ok_or_else(closed)?;
        let (commands, to_host) = async_channel::bounded(LANE_CAPACITY);
        let (from_host, notices) = async_channel::bounded(LANE_CAPACITY);
        // Each worker reports once; at most Hello + Read + Wrote + Stop.
        let (wake, reports) = mpsc::sync_channel(4);
        let client = Client {
            commands,
            stopping: Arc::new(AtomicBool::new(false)),
            wake,
        };
        let owner = client.clone();
        let joined = thread::spawn(move || {
            let writer = {
                let owner = owner.clone();
                thread::spawn(move || {
                    let result = write_records(stdin, to_host, &owner.stopping);
                    let _ = owner.wake.send(Signal::Wrote(result));
                })
            };
            let reader = {
                let owner = owner.clone();
                let from_host = from_host.clone();
                thread::spawn(move || {
                    let result = read_records(
                        BufReader::new(stdout),
                        &from_host,
                        &owner.commands,
                        &owner.stopping,
                        || {
                            let _ = owner.wake.send(Signal::Hello);
                        },
                    );
                    let _ = owner.wake.send(Signal::Read(result));
                })
            };
            let cause = await_close(reports, &owner);
            owner.halt();
            let finished = host.finish();
            from_host.close();
            let writer_joined = writer
                .join()
                .map_err(|_| io::Error::other("AE02 writer stopped unexpectedly"));
            let reader_joined = reader
                .join()
                .map_err(|_| io::Error::other("AE02 reader stopped unexpectedly"));
            cause.and(finished).and(writer_joined).and(reader_joined)
        });
        Ok(Self {
            client,
            notices,
            joined,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_bridge::split::{Change, FrameKey, FrameSequence, RequestId};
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

    fn frame_key(slot: Slot) -> FrameKey {
        FrameKey {
            session: SESSION,
            tag: FrameTag {
                surface: surface(slot),
                sequence: FrameSequence::new(1).unwrap(),
            },
        }
    }

    fn wire(frames: &[(FrameKey, Extent)]) -> Vec<u8> {
        let mut wire = Vec::new();
        split::write_hello(&mut wire, SESSION).unwrap();
        let mut credits = FrameCredits::new(
            SESSION,
            NonZeroUsize::new(2 * extent().rgba_bytes()).unwrap(),
        );
        for &(key, size) in frames {
            split::write_frame(
                &mut wire,
                &mut credits,
                key,
                size,
                &vec![0; size.rgba_bytes()],
            )
            .unwrap();
        }
        wire
    }

    #[test]
    fn one_ack_per_slot_only_after_transfer_and_writer_receipt() {
        let a = frame_key(Slot::A);
        let b = frame_key(Slot::B);
        let source = wire(&[(a, extent()), (b, extent())]);
        let (from_host, notices) = async_channel::bounded(LANE_CAPACITY);
        let (outbound, outgoing) = async_channel::bounded(LANE_CAPACITY);
        let reader = thread::spawn(move || {
            read_records(
                &source[..],
                &from_host,
                &outbound,
                &AtomicBool::new(false),
                || {},
            )
        });
        assert!(matches!(notices.recv_blocking().unwrap(), Notice::Hello));
        for key in [a, b] {
            let Notice::Pixels(lease) = notices.recv_blocking().unwrap() else {
                panic!("expected exactly one fixed-size frame");
            };
            assert!(outgoing.is_empty());
            lease
                .transfer(|frame| {
                    assert_eq!(frame.key(), key);
                    assert_eq!(frame.rgba().len(), extent().rgba_bytes());
                    Ok(())
                })
                .unwrap();
            let WriteRequest::Ack(tag, written) = outgoing.recv_blocking().unwrap() else {
                panic!("expected the frame ACK");
            };
            assert_eq!(tag, key.tag);
            assert!(notices.is_empty());
            written.send(()).unwrap();
        }
        reader.join().unwrap().unwrap();
        assert!(outgoing.is_empty());
    }

    #[test]
    fn a_valid_wire_frame_for_a_different_surface_is_neither_transferred_nor_acked() {
        for (surface, size) in [
            (
                Surface {
                    view: View {
                        slot: Slot::A,
                        generation: BindingGeneration::new(9).unwrap(),
                    },
                    size: SizeGeneration::new(1).unwrap(),
                },
                extent(),
            ),
            (surface(Slot::A), Extent::new(180, 320).unwrap()),
            (
                Surface {
                    size: SizeGeneration::new(2).unwrap(),
                    ..surface(Slot::A)
                },
                extent(),
            ),
        ] {
            let mut key = frame_key(Slot::A);
            key.tag.surface = surface;
            let source = wire(&[(key, size)]);
            let (from_host, notices) = async_channel::bounded(LANE_CAPACITY);
            let (outbound, outgoing) = async_channel::bounded(LANE_CAPACITY);
            let error = read_records(
                &source[..],
                &from_host,
                &outbound,
                &AtomicBool::new(false),
                || {},
            )
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(matches!(notices.try_recv().unwrap(), Notice::Hello));
            assert!(notices.is_empty());
            assert!(outgoing.is_empty());
        }
    }

    #[test]
    fn dropping_the_ui_lease_does_not_send_an_ack() {
        let a = frame_key(Slot::A);
        let source = wire(&[(a, extent())]);
        let (from_host, notices) = async_channel::bounded(LANE_CAPACITY);
        let (outbound, outgoing) = async_channel::bounded(LANE_CAPACITY);
        let reader = thread::spawn(move || {
            read_records(
                &source[..],
                &from_host,
                &outbound,
                &AtomicBool::new(false),
                || {},
            )
        });
        assert!(matches!(notices.recv_blocking().unwrap(), Notice::Hello));
        let Notice::Pixels(lease) = notices.recv_blocking().unwrap() else {
            panic!("expected the frame lease");
        };
        drop(lease);
        assert_eq!(
            reader.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert!(outgoing.is_empty());
    }

    #[test]
    fn writer_serializes_commands_and_ack() {
        let (outbound, outgoing) = async_channel::bounded(LANE_CAPACITY);
        let open = Command::Change(
            RequestId::new(1).unwrap(),
            Change::Open(surface(Slot::A).view),
        );
        enqueue(&outbound, WriteRequest::Command(open.clone())).unwrap();
        let tag = frame_key(Slot::A).tag;
        let (mark, receipt) = mpsc::sync_channel(1);
        enqueue(&outbound, WriteRequest::Ack(tag, mark)).unwrap();
        outbound.close();
        let mut bytes = Vec::new();
        write_records(&mut bytes, outgoing, &AtomicBool::new(false)).unwrap();
        receipt.try_recv().unwrap();
        let mut input = &bytes[..];
        assert_eq!(split::read_hello(&mut input).unwrap(), SESSION);
        assert_eq!(
            split::read_command(&mut input, SESSION)
                .unwrap()
                .unwrap()
                .body,
            open
        );
        assert_eq!(
            split::read_command(&mut input, SESSION)
                .unwrap()
                .unwrap()
                .body,
            Command::FrameAck(tag)
        );
        assert!(split::read_command(&mut input, SESSION).unwrap().is_none());
    }
}
