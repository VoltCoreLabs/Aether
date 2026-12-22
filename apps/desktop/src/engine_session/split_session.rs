//! Owned child and bounded pipes for local AE02 at a fixed extent.
//! No launch policy, UI, AE01 fallback, or resize.
use std::{
    io::{self, BufReader, Read, Write},
    num::NonZeroUsize,
    process::{Child, ExitStatus},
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
    self, ActivationFrame, BindingGeneration, Change, Command, Event, Extent, Frame, FrameCredits,
    FrameTag, HostPacket, Message, PageField, RoutedInput, SessionId, SizeGeneration, Slot,
    Surface, View,
};

pub(crate) const WIDTH: u32 = 320;
pub(crate) const HEIGHT: u32 = 180;
pub(crate) const LANE_CAPACITY: usize = 16;
const HELLO_LIMIT: Duration = Duration::from_secs(20);
const HANDOFF_LIMIT: Duration = Duration::from_secs(5);
const EXIT_LIMIT: Duration = Duration::from_secs(5);
const ACTIVATION_TIMEOUT: &str = "AE02 activation payload deadline expired";

#[derive(Clone, Copy)]
pub(crate) struct PipeMode {
    pub(crate) session: SessionId,
    // The single-selection adapter validates which opening may use a frame.
    // Preview callers still require the original fixed A/B generations.
    pub(crate) selected_tabs: bool,
}

impl From<SessionId> for PipeMode {
    fn from(session: SessionId) -> Self {
        Self {
            session,
            selected_tabs: false,
        }
    }
}

pub(crate) fn index(slot: Slot) -> usize {
    match slot {
        Slot::A => 0,
        Slot::B => 1,
    }
}

pub(crate) fn surface(slot: Slot) -> Surface {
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

pub(crate) enum Notice {
    Hello,
    Event(Message<Event>),
    Pixels(Lease),
}

pub(crate) struct Lease {
    activation: Option<ActivationFrame>,
    frame: Frame,
    release: SyncSender<()>,
}

impl Lease {
    // This receipt means the bounded wire buffer was moved into (or released
    // by) the consumer. It doesn't mean GPUI has painted the image yet.
    pub(crate) fn transfer(
        self,
        use_frame: impl FnOnce(Frame) -> io::Result<()>,
    ) -> io::Result<()> {
        self.transfer_selected(|activation, frame| {
            if activation.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "an activation lease requires the selected tab owner",
                ));
            }
            use_frame(frame)
        })
    }

    /// The prefix and its immediate validated F share this one handoff.
    /// The tab owner, not the wire reader, knows the current Open/Select/Close.
    pub(crate) fn transfer_selected(
        self,
        use_frame: impl FnOnce(Option<ActivationFrame>, Frame) -> io::Result<()>,
    ) -> io::Result<()> {
        use_frame(self.activation, self.frame)?;
        self.release.send(()).map_err(|_| closed())
    }
}

enum WriteRequest {
    Command(Command),
    Ack(FrameTag, SyncSender<()>),
    Click([RoutedInput; 3]),
}

enum Signal {
    Ready,
    ActivationBy(Instant),
    Read(io::Result<()>),
    Wrote(io::Result<()>),
    Stop,
}

#[derive(Clone)]
pub(crate) struct Client {
    commands: Sender<WriteRequest>,
    stopping: Arc<AtomicBool>,
    wake: SyncSender<Signal>,
    selected_tabs: bool,
}

impl Client {
    pub(crate) fn send(&self, command: Command) -> io::Result<()> {
        if matches!(command, Command::FrameAck(_)) {
            return Err(io::Error::other("only the received lease can ACK a frame"));
        }
        let unsupported = match command {
            Command::Change(_, Change::Resize(..)) => true,
            Command::Change(_, Change::Close(_)) | Command::RequestActivationFrame { .. } => {
                !self.selected_tabs
            }
            Command::Change(_, Change::SetSplit(true)) => self.selected_tabs,
            _ => false,
        };
        if unsupported {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "change not supported by this bounded AE02 pipe mode",
            ));
        }
        if self.is_stopping() {
            return Err(closed());
        }
        enqueue(&self.commands, WriteRequest::Command(command))
    }

    pub(crate) fn click(&self, inputs: [RoutedInput; 3]) -> io::Result<()> {
        if self.is_stopping() {
            return Err(closed());
        }
        // Already-confirmed press/release stay adjacent on the writer. There
        // is no staging queue for gestures waiting on a focus receipt.
        enqueue(&self.commands, WriteRequest::Click(inputs))
    }

    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    fn halt(&self) -> bool {
        let first = !self.stopping.swap(true, Ordering::AcqRel);
        self.commands.close();
        first
    }

    pub(crate) fn stop(&self) {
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
    mode: PipeMode,
    mut source: impl Read,
    notices: &Sender<Notice>,
    owner: &Client,
) -> io::Result<()> {
    let PipeMode {
        session,
        selected_tabs,
    } = mode;
    if split::read_hello(&mut source)? != session {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected AE02 hello session",
        ));
    }
    let signal = |value| owner.wake.send(value).map_err(|_| closed());
    signal(Signal::Ready)?;
    enqueue(notices, Notice::Hello)?;
    // The host may have A and B on its wire. This reader deliberately holds
    // at most one undelivered 320 × 180 RGBA allocation; each GUI slot then
    // retains only its independently transferred latest image.
    let bytes = NonZeroUsize::new(extent().rgba_bytes()).unwrap();
    let mut credits = FrameCredits::new(session, bytes);
    while !owner.is_stopping() {
        let (activation, frame) = match split::read_host_packet(&mut source, &mut credits)? {
            Some(HostPacket::Frame(frame)) => (None, frame),
            Some(HostPacket::Event(event)) => {
                if let Event::Page(page) = &event.body
                    && let PageField::ActivationFrame(report) = page.field
                {
                    if !selected_tabs {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "unexpected activation in fixed AE02 preview",
                        ));
                    }
                    // If the child holds stdout open after its prefix, the owner
                    // still reaches cleanup. No prefix, partial frame or ACK leaks.
                    let by = Instant::now() + HANDOFF_LIMIT;
                    signal(Signal::ActivationBy(by))?;
                    let frame = split::read_activation_pixels(&mut source, &mut credits, &event)?;
                    if Instant::now() >= by {
                        return Err(timeout(ACTIVATION_TIMEOUT));
                    }
                    signal(Signal::Ready)?;
                    (Some(report), frame)
                } else {
                    enqueue(notices, Notice::Event(event))?;
                    continue;
                }
            }
            None => break,
        };
        let key = frame.key();
        let expected = surface(key.tag.surface.view.slot);
        if frame.extent() != extent()
            || key.tag.surface.size != expected.size
            || !selected_tabs && key.tag.surface != expected
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected AE02 surface or extent",
            ));
        }
        let (release, consumed) = mpsc::sync_channel(1);
        enqueue(
            notices,
            Notice::Pixels(Lease {
                activation,
                frame,
                release,
            }),
        )?;
        wait_receipt(consumed, &owner.stopping, "AE02 frame wasn't transferred")?;

        // The reader alone creates one exact ACK per released lease.
        // Keep its local lease until the sole writer has sent the ACK.
        let (written, acknowledged) = mpsc::sync_channel(1);
        enqueue(&owner.commands, WriteRequest::Ack(key.tag, written))?;
        wait_receipt(acknowledged, &owner.stopping, "AE02 ACK wasn't written")?;
        if !credits.acknowledge(&Message {
            session: key.session,
            body: Command::FrameAck(key.tag),
        }) {
            return Err(io::Error::other("AE02 ACK didn't match the held frame"));
        }
    }
    Ok(())
}

fn write_records(
    session: SessionId,
    mut sink: impl Write,
    commands: AsyncReceiver<WriteRequest>,
    stopping: &AtomicBool,
) -> io::Result<()> {
    split::write_hello(&mut sink, session)?;
    sink.flush()?;
    while !stopping.load(Ordering::Acquire) {
        let Ok(request) = commands.recv_blocking() else {
            break;
        };
        if stopping.load(Ordering::Acquire) {
            break;
        }
        let mut write = |body| split::write_command(&mut sink, &Message { session, body });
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

/// Report actual wait/try_wait evidence separately from the stream result.
/// A deadline outcome can still have an observed exit; it is not success.
pub(crate) enum Reap {
    Reaped {
        status: ExitStatus,
        after_deadline: bool,
    },
    NotReaped(io::Error),
}

pub(crate) struct Shutdown {
    stream: io::Result<()>,
    pub(crate) reap: Reap,
    workers: io::Result<()>,
}

impl Shutdown {
    pub(crate) fn into_result(self) -> io::Result<()> {
        let child = match self.reap {
            Reap::Reaped {
                after_deadline: true,
                ..
            } => Err(timeout("owned AE02 host didn't exit after EOF")),
            Reap::Reaped { status, .. } if !status.success() => Err(io::Error::other(format!(
                "owned AE02 host exited with {status}"
            ))),
            Reap::Reaped { .. } => Ok(()),
            Reap::NotReaped(error) => Err(error),
        };
        self.stream.and(child).and(self.workers)
    }
}

struct OwnedHost(Child);

impl OwnedHost {
    fn finish(&mut self) -> Reap {
        let deadline = Instant::now() + EXIT_LIMIT;
        loop {
            match self.0.try_wait() {
                Ok(Some(status)) => {
                    return Reap::Reaped {
                        status,
                        after_deadline: false,
                    };
                }
                Ok(None) => {}
                Err(error) => return Reap::NotReaped(error),
            }
            if Instant::now() >= deadline {
                // A race with orderly exit is harmless: only wait can prove the reap.
                let _ = self.0.kill();
                return match self.0.wait() {
                    Ok(status) => Reap::Reaped {
                        status,
                        after_deadline: true,
                    },
                    Err(error) => Reap::NotReaped(error),
                };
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
    let mut deadline = Some((Instant::now() + HELLO_LIMIT, "AE02 hello deadline expired"));
    loop {
        if client.is_stopping() {
            return Ok(());
        }
        let signal = if let Some((by, reason)) = deadline {
            rx.recv_timeout(by.saturating_duration_since(Instant::now()))
                .map_err(|error| match error {
                    RecvTimeoutError::Timeout => timeout(reason),
                    RecvTimeoutError::Disconnected => closed(),
                })?
        } else {
            rx.recv().map_err(|_| closed())?
        };
        match signal {
            Signal::Ready => deadline = None,
            Signal::ActivationBy(by) => deadline = Some((by, ACTIVATION_TIMEOUT)),
            Signal::Stop => return Ok(()),
            Signal::Read(result) | Signal::Wrote(result) => {
                return if client.is_stopping() { Ok(()) } else { result };
            }
        }
    }
}

pub(crate) struct SplitSession {
    pub(crate) client: Client,
    pub(crate) notices: AsyncReceiver<Notice>,
    pub(crate) joined: JoinHandle<Shutdown>,
}

impl SplitSession {
    /// Transfer an already spawned, owned local AE02 child with piped stdio.
    /// The caller selects the executable and supplies the unique session ID.
    pub(crate) fn attach(child: Child, mode: impl Into<PipeMode>) -> io::Result<Self> {
        let mut host = OwnedHost(child);
        let source = BufReader::new(host.0.stdout.take().ok_or_else(closed)?);
        let sink = host.0.stdin.take().ok_or_else(closed)?;
        Ok(Self::with_pipes(mode, source, sink, move || host.finish()))
    }

    /// The process adapter and scripted tests run exactly the same pipe worker.
    pub(crate) fn with_pipes(
        mode: impl Into<PipeMode>,
        source: impl Read + Send + 'static,
        sink: impl Write + Send + 'static,
        finish: impl FnOnce() -> Reap + Send + 'static,
    ) -> Self {
        let mode = mode.into();
        let session = mode.session;
        let (commands, to_host) = async_channel::bounded(LANE_CAPACITY);
        let (from_host, notices) = async_channel::bounded(LANE_CAPACITY);
        // Bounded control lane: one synchronous reader owns the optional
        // activation deadline. Stop/terminal signals unblock the owner.
        let (wake, reports) = mpsc::sync_channel(4);
        let client = Client {
            commands,
            stopping: Arc::new(AtomicBool::new(false)),
            wake,
            selected_tabs: mode.selected_tabs,
        };
        let owner = client.clone();
        let joined = thread::spawn(move || {
            let writer = {
                let owner = owner.clone();
                thread::spawn(move || {
                    let result = write_records(session, sink, to_host, &owner.stopping);
                    let _ = owner.wake.send(Signal::Wrote(result));
                })
            };
            let reader = {
                let owner = owner.clone();
                let from_host = from_host.clone();
                thread::spawn(move || {
                    let result = read_records(mode, source, &from_host, &owner);
                    let _ = owner.wake.send(Signal::Read(result));
                })
            };
            let cause = await_close(reports, &owner);
            owner.halt();
            let reap = finish();
            from_host.close();
            let writer_joined = writer
                .join()
                .map_err(|_| io::Error::other("AE02 writer stopped unexpectedly"));
            let reader_joined = reader
                .join()
                .map_err(|_| io::Error::other("AE02 reader stopped unexpectedly"));
            Shutdown {
                stream: cause,
                reap,
                workers: writer_joined.and(reader_joined),
            }
        });
        Self {
            client,
            notices,
            joined,
        }
    }
}
