//! Experimental AE02 host transport. It owns a bounded software pair on
//! the Servo thread. The two pipe workers move only bounded wire data; no
//! WebView or rendering context leaves its owner.
#[path = "activation_frame.rs"]
mod activation_frame;
#[path = "reveal_readback.rs"]
mod reveal_readback;

use super::viewport_budget::ViewportProfile;

use crate::page_server::PageServer;
use activation_frame::{Activation, Ticket};
use browser_engine::BrowserEngine;
use engine_servo::local_views::{
    Direction, LocalViewPair, PeerOpenError, Slot as EngineSlot, TraversalReceipt,
};
use engine_servo::{Action, Engine, Event as ServoEvent};
use render_bridge::control::Control;
use render_bridge::split::{
    self, BindingGeneration, Change, Command, Event, Extent, Focus, FocusGate, FrameCredits,
    FrameKey, FrameSequence, FrameTag, Message, PageEvent, PageField, RequestId, RoutedInput,
    SessionId, SizeGeneration, Slot, Surface, View, Viewport,
};
use reveal_readback::{
    Binding, Readback, Reply, RevealMark, RevealPolicy, RevealStep, blocks_frame,
    retain_reveal_on_close, reveal_after_visibility_change,
};
use std::io::{self, BufReader, Read, Write};
use std::num::{NonZeroU16, NonZeroUsize};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const SLOTS: [Slot; 2] = [Slot::A, Slot::B];
// Match the existing host command window. Event receipts have a separate lane
// of the same size, not the frame storage or a new throughput target.
const QUEUE_LIMIT: usize = 64;
const IDLE_WAIT: Duration = Duration::from_secs(60);
// A safety cutoff for a stalled pipe, not a frame, resize, or load deadline.
const PIPE_LIMIT: Duration = Duration::from_secs(5);
const RESIZE_LIMIT: Duration = Duration::from_secs(10);
// One total observation budget; another command or event cannot reset it.
const TRAVERSAL_LIMIT: Duration = Duration::from_secs(10);

type Wake = Box<dyn Fn() + Send>;

fn index(slot: Slot) -> usize {
    usize::from(slot == Slot::B)
}

fn other(slot: Slot) -> Slot {
    match slot {
        Slot::A => Slot::B,
        Slot::B => Slot::A,
    }
}

fn surface(view: View) -> Surface {
    Surface {
        view,
        size: SizeGeneration::new(1).expect("initial size generation"),
    }
}

fn msg<T>(session: SessionId, body: T) -> Message<T> {
    Message { session, body }
}

pub(super) fn run(profile: ViewportProfile) -> io::Result<()> {
    // This stage is intentionally software-only. Do not change the process's
    // environment or silently claim that the hardware interop path works.
    if std::env::var_os("AETHER_GPU").is_some_and(|gpu| gpu == "1") {
        return Err(io::Error::other("AE02 split requires software rendering"));
    }
    // The host and writer use the same immutable two-slot cap. It covers
    // pending readbacks and leased CPU pixels, not Servo's internal resources.
    let bytes = profile
        .frame_budget(SLOTS.len())
        .ok_or_else(|| io::Error::other("invalid AE02 frame budget"))?;
    let mut input = InputPipe::start()?;
    let pages = PageServer::start(std::env::var("AETHER_THEME").ok())?;
    let engine = engine_servo::create();
    let writer_wake = Box::new(engine.notifier());
    let reader_wake = Box::new(engine.notifier());
    let mut host = Host::new(input.session, pages.port(), engine, profile, bytes);
    let output = OutputPipe::start(input.session, bytes, writer_wake);

    let result = match output {
        Ok(output) => {
            let served = input
                .begin(reader_wake)
                .and_then(|()| host.serve(&mut input, &output));
            host.shutdown();
            served.and(output.finish())
        }
        Err(error) => {
            host.shutdown();
            Err(error)
        }
    };
    result.and(pages.shutdown())
}

struct InputPipe {
    session: SessionId,
    start: SyncSender<Wake>,
    commands: Receiver<Message<Command>>,
    partial_since: Arc<Mutex<Option<Instant>>>,
    done: Receiver<io::Result<()>>,
    worker: Option<JoinHandle<()>>,
}

impl InputPipe {
    fn start() -> io::Result<Self> {
        let (hello_tx, hello) = mpsc::sync_channel(1);
        let (start, go) = mpsc::sync_channel::<Wake>(1);
        let (commands_tx, commands) =
            split::command_channel(NonZeroUsize::new(QUEUE_LIMIT).unwrap());
        let (done_tx, done) = mpsc::sync_channel(1);
        let partial_since = Arc::new(Mutex::new(None));
        let partial = Arc::clone(&partial_since);
        let worker = thread::Builder::new()
            .name("aether-ae02-input".into())
            .spawn(move || {
                let mut reader = BufReader::new(io::stdin().lock());
                let session = match split::read_hello(&mut reader) {
                    Ok(session) => session,
                    Err(error) => {
                        let _ = hello_tx.try_send(Err(error));
                        return;
                    }
                };
                if hello_tx.try_send(Ok(session)).is_err() {
                    return;
                }
                let Ok(wake) = go.recv() else { return };
                let mut reader = PartialRead {
                    reader,
                    partial,
                    wake: wake.as_ref(),
                };
                let result = loop {
                    let next = split::read_command(&mut reader, session);
                    *reader.partial.lock().unwrap() = None;
                    match next {
                        Ok(Some(command)) => {
                            if commands_tx.send(command).is_err() {
                                break Ok(());
                            }
                            wake();
                        }
                        Ok(None) => break Ok(()),
                        Err(error) => break Err(error),
                    }
                };
                let _ = done_tx.try_send(result);
                // After disconnect the owner may join: the worker no longer reads
                // stdin, and only the non-blocking wake remains.
                drop(commands_tx);
                wake();
            })?;
        let session = hello
            .recv_timeout(PIPE_LIMIT)
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => {
                    io::Error::new(io::ErrorKind::TimedOut, "AE02 hello timed out")
                }
                mpsc::RecvTimeoutError::Disconnected => {
                    io::Error::other("AE02 reader stopped before hello")
                }
            })??;
        Ok(Self {
            session,
            start,
            commands,
            partial_since,
            done,
            worker: Some(worker),
        })
    }

    fn begin(&self, wake: Wake) -> io::Result<()> {
        self.start
            .try_send(wake)
            .map_err(|_| io::Error::other("AE02 reader stopped"))
    }

    fn wait_limit(&self) -> io::Result<Duration> {
        remaining(
            *self.partial_since.lock().unwrap(),
            "incomplete AE02 command timed out",
        )
    }

    fn end(&mut self) -> io::Result<()> {
        let status = self
            .done
            .try_recv()
            .map_err(|_| io::Error::other("missing AE02 reader result"))?;
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| io::Error::other("AE02 reader panicked"))?;
        }
        status
    }
}

struct PartialRead<'a, R> {
    reader: R,
    partial: Arc<Mutex<Option<Instant>>>,
    wake: &'a dyn Fn(),
}

impl<R: Read> Read for PartialRead<'_, R> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let read = self.reader.read(bytes)?;
        if read != 0 {
            let mut since = self.partial.lock().unwrap();
            if since.is_none() {
                *since = Some(Instant::now());
                (self.wake)();
            }
        }
        Ok(read)
    }
}

fn remaining(since: Option<Instant>, reason: &'static str) -> io::Result<Duration> {
    let Some(since) = since else {
        return Ok(IDLE_WAIT);
    };
    let time = PIPE_LIMIT.saturating_sub(since.elapsed());
    if time.is_zero() {
        Err(io::Error::new(io::ErrorKind::TimedOut, reason))
    } else {
        Ok(time)
    }
}

struct Captured {
    key: FrameKey,
    extent: Extent,
    pixels: Vec<u8>,
    activation: Option<(RequestId, RequestId)>,
}

fn write_captured(
    out: &mut impl Write,
    encoder: &mut FrameCredits,
    frame: &Captured,
) -> io::Result<()> {
    if let Some((request, activation)) = frame.activation {
        split::write_event(
            out,
            &msg(
                frame.key.session,
                Event::Page(PageEvent::activation_frame(
                    request,
                    activation,
                    frame.key.tag,
                )),
            ),
        )?;
    }
    split::write_frame(out, encoder, frame.key, frame.extent, &frame.pixels)
}

type FrameReply = Reply<io::Result<Captured>>;

struct PendingResize {
    surface: Surface,
    extent: Extent,
    deadline: Instant,
    reply: Option<FrameReply>,
}

impl PendingResize {
    fn remaining(&self) -> io::Result<Duration> {
        let remain = self.deadline.saturating_duration_since(Instant::now());
        if remain.is_zero() {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "AE02 resize did not produce a frame",
            ))
        } else {
            Ok(remain)
        }
    }
}

type PendingReveal = Readback<io::Result<Captured>>;

#[derive(Default)]
struct Progress {
    pending: usize,
    since: Option<Instant>,
    written: [Option<FrameKey>; 2],
    focus: Option<Focus>,
    failed: bool,
}

impl Progress {
    fn queued(&mut self) {
        self.pending += 1;
        if self.since.is_none() {
            self.since = Some(Instant::now());
        }
    }

    fn flushed(&mut self, frame: Option<FrameKey>, focus: Option<Focus>) {
        self.pending -= 1;
        self.since = (self.pending != 0).then(Instant::now);
        if let Some(key) = frame {
            self.written[index(key.tag.surface.view.slot)] = Some(key);
        }
        if focus.is_some() {
            self.focus = focus;
        }
    }
}

struct OutputPipe {
    events: SyncSender<Message<Event>>,
    frames: [SyncSender<Captured>; 2],
    wake: SyncSender<()>,
    progress: Arc<Mutex<Progress>>,
    done: Receiver<io::Result<()>>,
    worker: JoinHandle<()>,
}

impl OutputPipe {
    fn start(session: SessionId, bytes: NonZeroUsize, notify: Wake) -> io::Result<Self> {
        let (events, rx) = split::event_channel(NonZeroUsize::new(QUEUE_LIMIT).unwrap());
        let [(a_tx, a_rx), (b_tx, b_rx)] = std::array::from_fn(|_| mpsc::sync_channel(1));
        let (wake, ready) = mpsc::sync_channel(1);
        let (done_tx, done) = mpsc::sync_channel(1);
        let mut initial = Progress::default();
        initial.queued(); // handshake echo
        let progress = Arc::new(Mutex::new(initial));
        let state = Arc::clone(&progress);
        let worker = thread::Builder::new()
            .name("aether-ae02-output".into())
            .spawn(move || {
                let result = write_records(
                    session,
                    bytes,
                    rx,
                    [a_rx, b_rx],
                    ready,
                    &state,
                    notify.as_ref(),
                );
                state.lock().unwrap().failed = result.is_err();
                let _ = done_tx.try_send(result);
                notify();
            })?;
        Ok(Self {
            events,
            frames: [a_tx, b_tx],
            wake,
            progress,
            done,
            worker,
        })
    }

    fn event(&self, event: Message<Event>) -> io::Result<()> {
        let mut progress = self.progress.lock().unwrap();
        self.events
            .try_send(event)
            .map_err(|_| io::Error::other("AE02 event lane unavailable"))?;
        progress.queued();
        let _ = self.wake.try_send(());
        Ok(())
    }

    fn frame(&self, frame: Captured) -> io::Result<()> {
        let mut progress = self.progress.lock().unwrap();
        let slot = index(frame.key.tag.surface.view.slot);
        self.frames[slot]
            .try_send(frame)
            .map_err(|_| io::Error::other("AE02 frame slot unavailable"))?;
        progress.queued();
        let _ = self.wake.try_send(());
        Ok(())
    }

    fn observe(&self) -> io::Result<([Option<FrameKey>; 2], Option<Focus>)> {
        let mut progress = self.progress.lock().unwrap();
        if progress.failed {
            return Err(io::Error::other("AE02 output failed"));
        }
        Ok((std::mem::take(&mut progress.written), progress.focus))
    }

    fn wait_limit(&self) -> io::Result<Duration> {
        remaining(
            self.progress.lock().unwrap().since,
            "AE02 stdout made no progress",
        )
    }

    fn finish(self) -> io::Result<()> {
        let Self {
            events,
            frames,
            wake,
            done,
            worker,
            ..
        } = self;
        drop(events);
        drop(frames);
        drop(wake);
        let result = done.recv_timeout(PIPE_LIMIT).map_err(|error| {
            // A blocking OS pipe cannot be joined here. The AE02 entrypoint
            // returns from the process once Servo and the loopback server stop.
            io::Error::new(io::ErrorKind::TimedOut, error)
        })?;
        worker
            .join()
            .map_err(|_| io::Error::other("AE02 writer panicked"))?;
        result
    }
}

fn write_records(
    session: SessionId,
    bytes: NonZeroUsize,
    events: Receiver<Message<Event>>,
    frames: [Receiver<Captured>; 2],
    ready: Receiver<()>,
    progress: &Mutex<Progress>,
    notify: &dyn Fn(),
) -> io::Result<()> {
    let mut out = io::stdout().lock();
    split::write_hello(&mut out, session)?;
    out.flush()?;
    progress.lock().unwrap().flushed(None, None);
    notify();
    let mut encoder = FrameCredits::new(session, bytes);
    loop {
        let mut sent = false;
        // At most one event and one frame per slot in this pass. Event traffic
        // does not starve ready frames, nor do A's pixels monopolize B's slot.
        if let Ok(event) = events.try_recv() {
            split::write_event(&mut out, &event)?;
            let focus = match event.body {
                Event::FocusConfirmed(focus) => Some(focus),
                _ => None,
            };
            out.flush()?;
            progress.lock().unwrap().flushed(None, focus);
            notify();
            sent = true;
        }
        for lane in &frames {
            if let Ok(frame) = lane.try_recv() {
                let key = frame.key;
                // Optional typed prefix and its frame are one writer item.
                write_captured(&mut out, &mut encoder, &frame)?;
                out.flush()?;
                drop(frame);
                // Only the encoder's local accounting is released here.
                // The owner's lease still needs the real peer ACK.
                if !encoder.acknowledge(&msg(session, Command::FrameAck(key.tag))) {
                    return Err(io::Error::other("AE02 writer lost its encoding credit"));
                }
                progress.lock().unwrap().flushed(Some(key), None);
                notify();
                sent = true;
            }
        }
        if !sent && ready.recv().is_err() {
            return Ok(());
        }
    }
}

enum Views {
    Single { slot: Option<Slot>, engine: Engine },
    Pair { first: Slot, pair: LocalViewPair },
}

impl Views {
    fn engine(&self) -> &Engine {
        match self {
            Self::Single { engine, .. } => engine,
            Self::Pair { pair, .. } => pair.active(),
        }
    }

    fn selected(&self) -> Option<Slot> {
        match self {
            Self::Single { slot, .. } => *slot,
            Self::Pair { first, pair } => Some(wire_slot(*first, pair.selected())),
        }
    }

    fn visible_extent(&self, slot: Slot) -> Option<(u32, u32)> {
        match self {
            Self::Single {
                slot: Some(active),
                engine,
            } if *active == slot => engine.visible_local_extent(),
            Self::Pair { first, pair } => pair.visible_slot_extent(engine_slot(*first, slot)),
            Self::Single { .. } => None,
        }
    }

    fn select(&mut self, slot: Slot) -> io::Result<()> {
        if let Self::Pair { first, pair } = self {
            pair.select(engine_slot(*first, slot))
                .map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn tick(&mut self) -> io::Result<[Vec<ServoEvent>; 2]> {
        let mut events = [Vec::new(), Vec::new()];
        match self {
            Self::Single { slot, engine } => {
                engine.tick();
                if let Some(slot) = slot {
                    events[index(*slot)] = engine.events();
                }
            }
            Self::Pair { first, pair } => {
                let selected = wire_slot(*first, pair.selected());
                events[index(other(selected))] = pair.tick().map_err(io::Error::other)?;
                events[index(selected)] = pair.active().events();
            }
        }
        Ok(events)
    }

    fn visible_scale(&self, slot: Slot) -> Option<f32> {
        match self {
            Self::Single {
                slot: Some(active),
                engine,
            } if *active == slot => engine.visible_local_scale(),
            Self::Pair { first, pair } => pair.visible_slot_scale(engine_slot(*first, slot)),
            Self::Single { .. } => None,
        }
    }

    fn resize_slot(&mut self, slot: Slot, viewport: Viewport) -> io::Result<bool> {
        let extent = viewport.extent();
        let scale = viewport.scale();
        match self {
            Self::Pair { first, pair } => pair
                .resize_visible_slot(
                    engine_slot(*first, slot),
                    extent.width(),
                    extent.height(),
                    scale,
                )
                .map_err(io::Error::other),
            Self::Single {
                slot: Some(active),
                engine,
            } if *active == slot && engine.visible_local_extent().is_some() => {
                Ok(engine.resize(extent.width(), extent.height(), scale))
            }
            Self::Single { .. } => Ok(false),
        }
    }

    fn request_ready_screenshot(
        &self,
        slot: Slot,
        key: FrameKey,
        extent: Extent,
        sink: FrameReply,
    ) -> bool {
        let dimensions = (extent.width(), extent.height());
        let complete = move |image: Option<((u32, u32), Vec<u8>)>| {
            let frame = image
                .filter(|(size, _)| *size == dimensions)
                .map(|(_, pixels)| Captured {
                    key,
                    extent,
                    pixels,
                    activation: None,
                })
                .ok_or_else(|| io::Error::other("invalid AE02 resize screenshot"));
            sink.replace(Some(frame));
        };
        match self {
            Self::Pair { first, pair } => {
                pair.request_ready_slot_screenshot(engine_slot(*first, slot), move |image| {
                    complete(image.map(|image| (image.dimensions(), image.into_raw())));
                })
            }
            Self::Single {
                slot: Some(active),
                engine,
            } if *active == slot => engine.request_ready_screenshot(move |image| {
                complete(image.map(|image| (image.dimensions(), image.into_raw())));
            }),
            Self::Single { .. } => false,
        }
    }

    fn paint_pending_screenshot(&self, slot: Slot) -> io::Result<()> {
        match self {
            Self::Pair { first, pair } => pair
                .paint_pending_slot_screenshot(engine_slot(*first, slot))
                .map_err(io::Error::other),
            Self::Single {
                slot: Some(active),
                engine,
            } if *active == slot => {
                engine.paint_pending_screenshot();
                Ok(())
            }
            Self::Single { .. } => Err(io::Error::other("AE02 frame fence lost its local view")),
        }
    }

    fn drain_cancelled_screenshot(&self, slot: Slot) -> io::Result<()> {
        match self {
            Self::Pair { first, pair } => pair
                .drain_slot_screenshot(engine_slot(*first, slot))
                .map_err(io::Error::other),
            Self::Single {
                slot: Some(active),
                engine,
            } if *active == slot => {
                // The exact WebView survived closing the other slot.
                engine.paint_pending_screenshot();
                Ok(())
            }
            Self::Single { .. } => Ok(()),
        }
    }

    fn pixels(&mut self, slot: Slot, extent: Extent) -> io::Result<Option<Vec<u8>>> {
        match self {
            Self::Single { engine, .. } => engine.try_take_frame().map_err(io::Error::other),
            Self::Pair { first, pair } => {
                let requested = engine_slot(*first, slot);
                let frame = pair.take_slot_frame(requested).map_err(io::Error::other)?;
                if let Some(frame) = frame {
                    if frame.slot != requested
                        || frame.width != extent.width()
                        || frame.height != extent.height()
                    {
                        return Err(io::Error::other("AE02 slot or configured extent changed"));
                    }
                    Ok(Some(frame.rgba))
                } else {
                    Ok(None)
                }
            }
        }
    }

    fn shutdown(self) {
        match self {
            Self::Single { engine, .. } => engine.shutdown(),
            Self::Pair { pair, .. } => pair.shutdown(),
        }
    }
}

fn engine_slot(first: Slot, wire: Slot) -> EngineSlot {
    if wire == first {
        EngineSlot::First
    } else {
        EngineSlot::Second
    }
}

fn wire_slot(first: Slot, engine: EngineSlot) -> Slot {
    match engine {
        EngineSlot::First => first,
        EngineSlot::Second => other(first),
    }
}

struct Lease {
    key: FrameKey,
    peer_ack: bool,
    writer_done: bool,
}

fn admit_request<R>(
    previous: Option<RequestId>,
    waiting: &mut Option<PendingTraversal<R>>,
    request: RequestId,
) -> io::Result<bool> {
    // Rejected(request) would alias a live observer on this protocol. An
    // invalid peer cannot receive two different answers for that token.
    if waiting.as_ref().is_some_and(|p| p.request == request) {
        *waiting = None;
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "request id aliases an outstanding traversal",
        ));
    }
    Ok(previous.is_none_or(|id| request > id))
}

fn traversal_state(
    view: View,
    selected: Option<View>,
    supersedes: Option<View>,
    expired: bool,
    processed: bool,
) -> Option<split::TraversalState> {
    use split::TraversalState::*;
    if selected != Some(view) || supersedes == Some(view) {
        Some(Retired)
    } else if expired {
        Some(Unconfirmed)
    } else if processed {
        Some(Processed)
    } else {
        None
    }
}

struct PendingTraversal<R = TraversalReceipt> {
    request: RequestId,
    view: View,
    receipt: R,
    until: Instant,
}

struct Host {
    traversal: Option<PendingTraversal>,
    session: SessionId,
    port: NonZeroU16,
    views: Option<Views>,
    bound: [Option<Binding>; 2],
    generation: [Option<BindingGeneration>; 2],
    sequence: [u64; 2],
    request: Option<RequestId>,
    activation: Activation,
    focused: FocusGate,
    focus_valid: bool,
    waiting_focus: Option<Focus>,
    credits: FrameCredits,
    frame_bytes: NonZeroUsize,
    viewport_profile: ViewportProfile,
    leases: [Option<Lease>; 2],
    split: bool,
    resize: Option<PendingResize>,
    published: [Option<Binding>; 2],
    visibility: u64,
    reveal: [Option<RevealMark>; 2],
    pending_reveal: [Option<PendingReveal>; 2],
}

impl Host {
    fn new(
        session: SessionId,
        port: NonZeroU16,
        engine: Engine,
        viewport_profile: ViewportProfile,
        bytes: NonZeroUsize,
    ) -> Self {
        Self {
            session,
            port,
            views: Some(Views::Single { slot: None, engine }),
            bound: [None; 2],
            generation: [None; 2],
            sequence: [0; 2],
            request: None,
            traversal: None,
            activation: Activation::default(),
            focused: FocusGate::new(session),
            focus_valid: false,
            waiting_focus: None,
            credits: FrameCredits::new(session, bytes),
            frame_bytes: bytes,
            viewport_profile,
            leases: [None, None],
            split: false,
            resize: None,
            published: [None; 2],
            visibility: 0,
            reveal: [None, None],
            pending_reveal: [None, None],
        }
    }

    fn views(&self) -> &Views {
        self.views.as_ref().expect("owned Servo")
    }

    fn views_mut(&mut self) -> &mut Views {
        self.views.as_mut().expect("owned Servo")
    }

    fn current(&self, view: View) -> bool {
        self.bound[index(view.slot)].is_some_and(|binding| binding.surface.view == view)
    }

    fn open(&mut self, view: View) -> io::Result<bool> {
        let i = index(view.slot);
        if self.bound[i].is_some() || self.generation[i].is_some_and(|prev| prev >= view.generation)
        {
            return Ok(false);
        }
        // Both a staged peer and a reopened last slot inherit the established
        // backing extent. Admit it before constructing another owned surface.
        let (width, height) = self.views().engine().configured_extent();
        let extent = Extent::new(width, height)
            .filter(|extent| self.viewport_profile.admits_extent(*extent))
            .ok_or_else(|| io::Error::other("AE02 inherited extent exceeds its slot budget"))?;
        let existing = self.views.take().expect("owned Servo");
        self.views = Some(match existing {
            Views::Single {
                slot: None,
                mut engine,
            } => {
                engine.open_local(self.port);
                engine.focus(false);
                Views::Single {
                    slot: Some(view.slot),
                    engine,
                }
            }
            Views::Single {
                slot: Some(first),
                engine,
            } => {
                match LocalViewPair::from_active(engine) {
                    Ok(pair) => Views::Pair { first, pair },
                    Err((engine, reason)) => {
                        self.views = Some(Views::Single {
                            slot: Some(first),
                            engine: *engine,
                        });
                        if matches!(reason, PeerOpenError::RestoreActiveSurface) {
                            return Err(io::Error::other(
                                "could not restore the selected local surface",
                            ));
                        }
                        // A's initial local URL may not have been committed yet.
                        return Ok(false);
                    }
                }
            }
            already => {
                self.views = Some(already);
                return Ok(false);
            }
        });
        if self.views().engine().configured_extent() != (width, height) {
            return Err(io::Error::other("AE02 inherited backing extent changed"));
        }
        self.bound[i] = Some(Binding {
            surface: surface(view),
            extent,
        });
        self.generation[i] = Some(view.generation);
        Ok(true)
    }

    fn close(&mut self, view: View) -> io::Result<()> {
        let before = SLOTS.map(|slot| self.visible_binding(slot));
        self.clear_focus();
        let existing = self.views.take().expect("owned Servo");
        self.views = Some(match existing {
            Views::Single { mut engine, .. } => {
                engine.close();
                Views::Single { slot: None, engine }
            }
            Views::Pair { first, mut pair } => {
                let remaining = other(view.slot);
                if let Err(error) = pair.select(engine_slot(first, remaining)) {
                    self.views = Some(Views::Pair { first, pair });
                    return Err(io::Error::other(error));
                }
                let engine = pair.into_active();
                engine.focus(false);
                Views::Single {
                    slot: Some(remaining),
                    engine,
                }
            }
        });
        // Do not free its old lease: the peer can still own the pixels.
        self.bound[index(view.slot)] = None;
        self.split = false;
        for (slot, before) in SLOTS.into_iter().zip(before) {
            let i = index(slot);
            self.reveal[i] =
                retain_reveal_on_close(self.reveal[i], before, self.visible_binding(slot));
        }
        Ok(())
    }

    fn clear_focus(&mut self) {
        self.focus_valid = false;
        self.views().engine().focus(false);
    }

    fn resize(&mut self, previous: Surface, viewport: Viewport) -> io::Result<bool> {
        let slot = previous.view.slot;
        let i = index(slot);
        let Some(binding) = self.bound[i] else {
            return Ok(false);
        };
        let extent = viewport.extent();
        if !self.viewport_profile.admits_resize(viewport) {
            return Ok(false);
        }
        let Some(previous_scale) = self.views().visible_scale(slot) else {
            return Ok(false);
        };
        if previous != binding.surface
            || (!self.split
                && (self.views().selected() != Some(slot)
                    || self.views().visible_extent(slot)
                        != Some((binding.extent.width(), binding.extent.height()))))
            || (extent == binding.extent && viewport.scale() == previous_scale)
            // Reject only a competing fenced operation, before it changes the
            // backing extent or focus and gains its own completion deadline.
            || self.pending_reveal.iter().any(Option::is_some)
        {
            return Ok(false);
        }
        let Some(size) = previous
            .size
            .get()
            .checked_add(1)
            .and_then(SizeGeneration::new)
        else {
            return Ok(false);
        };
        if !self.views_mut().resize_slot(slot, viewport)? {
            return Ok(false);
        }
        // A different visible slot changes neither the selected route nor
        // its already-confirmed focus. Resizing the focused slot does both.
        if self.views().selected() == Some(slot) {
            self.clear_focus();
        }
        let surface = Surface {
            view: previous.view,
            size,
        };
        self.bound[i] = Some(Binding { surface, extent });
        self.reveal[i] = None;
        self.resize = Some(PendingResize {
            surface,
            extent,
            deadline: Instant::now() + RESIZE_LIMIT,
            reply: None,
        });
        Ok(true)
    }

    fn change(&mut self, change: Change) -> io::Result<bool> {
        // Keep the selected context and binding stable until the screenshot
        // resolves. ACKs and the other slot's event/frame lanes keep moving.
        if self.resize.is_some() {
            return Ok(false);
        }
        match change {
            Change::Open(view) => self.open(view),
            Change::Close(view) if self.current(view) => {
                self.close(view)?;
                Ok(true)
            }
            Change::Select(view) if self.current(view) => {
                self.clear_focus();
                self.select(view.slot)?;
                // Selection can implicitly focus a Servo view; AE02 input
                // still requires an explicit confirmed focus generation.
                self.clear_focus();
                Ok(true)
            }
            Change::SetSplit(split) => {
                if !self.viewport_profile.admits_split(split) {
                    return Ok(false);
                }
                let before = SLOTS.map(|slot| self.visible_binding(slot));
                if let Views::Pair { pair, .. } = self.views_mut() {
                    pair.set_split(split).map_err(io::Error::other)?;
                    if self.split != split {
                        self.split = split;
                        self.update_reveals(before, split)?;
                    }
                    Ok(true)
                } else {
                    Ok(!split)
                }
            }
            Change::Reload(view) => {
                // Reload targets the selection, not an arbitrary view or the
                // web keyboard focus. Keep the current history entry.
                if self.views().selected() != Some(view.slot)
                    || self
                        .visible_binding(view.slot)
                        .is_none_or(|binding| binding.surface.view != view)
                {
                    return Ok(false);
                }
                self.views().engine().reload();
                Ok(true)
            }
            Change::PageZoom(target, percent) => {
                // Like reload, this is a selected-tab toolbar action. The exact
                // visible size generation must still match, without web focus.
                let slot = target.view.slot;
                Ok(self.views().selected() == Some(slot)
                    && self
                        .visible_binding(slot)
                        .is_some_and(|binding| binding.surface == target)
                    && self.views().engine().set_page_zoom(percent))
            }
            // Applied means the resize was requested, not that it painted.
            Change::Resize(previous, viewport) => self.resize(previous, viewport),
            Change::Close(_) | Change::Select(_) => Ok(false),
        }
    }

    fn visible_binding(&self, slot: Slot) -> Option<Binding> {
        self.bound[index(slot)].filter(|binding| {
            self.views().visible_extent(slot)
                == Some((binding.extent.width(), binding.extent.height()))
        })
    }

    fn select(&mut self, slot: Slot) -> io::Result<()> {
        let before = SLOTS.map(|slot| self.visible_binding(slot));
        self.views_mut().select(slot)?;
        self.update_reveals(before, false)
    }

    fn update_reveals(
        &mut self,
        before: [Option<Binding>; 2],
        split_just_enabled: bool,
    ) -> io::Result<()> {
        let selected_slot = self.views().selected();
        for (slot, before) in SLOTS.into_iter().zip(before) {
            let i = index(slot);
            // The first newly visible peer is not ready merely because the
            // renderer produced some pixels before its document finished.
            let policy = if split_just_enabled && selected_slot.is_some_and(|active| active != slot)
            {
                RevealPolicy::FirstSplitPeer
            } else {
                RevealPolicy::ReturningOnly
            };
            self.reveal[i] = reveal_after_visibility_change(
                policy,
                self.reveal[i],
                before,
                self.visible_binding(slot),
                self.published[i],
                &mut self.visibility,
            )?;
        }
        Ok(())
    }

    fn focus(&mut self, focus: Focus) -> io::Result<Event> {
        if !self.focused.request(msg(self.session, focus)) {
            return Ok(Event::FocusRejected(focus.generation));
        }
        self.clear_focus();
        let event = match focus.target {
            None => Event::FocusConfirmed(focus),
            Some(target) if self.resize.is_none() && self.current(target) => {
                self.select(target.slot)?;
                self.views().engine().focus(true);
                // This was an explicit focus request, not merely a selection.
                self.focus_valid = true;
                Event::FocusConfirmed(focus)
            }
            Some(_) => Event::FocusRejected(focus.generation),
        };
        if let Event::FocusConfirmed(confirmed) = event
            && let Views::Pair { first, pair } = self.views()
            && SLOTS.into_iter().any(|slot| {
                pair.focused(engine_slot(*first, slot))
                    != confirmed.target.is_some_and(|view| view.slot == slot)
            })
        {
            return Err(io::Error::other(
                "AE02 could not confirm the requested local focus",
            ));
        }
        assert!(self.focused.reply(&msg(self.session, event.clone())));
        Ok(event)
    }

    fn input(&self, input: RoutedInput) {
        let view = input.surface.view;
        if !self.focus_valid
            || self.views().selected() != Some(view.slot)
            || self
                .resize
                .as_ref()
                .is_some_and(|resize| resize.surface.view == view)
            || self.bound[index(view.slot)].is_none_or(|binding| input.surface != binding.surface)
            || !self.focused.permits(self.session, &input)
        {
            return;
        }
        let active = self.views().engine();
        match input.input.into_control() {
            Control::Pointer(tag, x, y, d) => {
                let action = match tag {
                    b'D' => Action::Down,
                    b'U' => Action::Up,
                    b'W' => Action::Wheel(d.into()),
                    _ => Action::Move,
                };
                active.pointer(x, y, 1., action);
            }
            Control::Text(c) => active.text(&c.to_string()),
            Control::Enter => active.edit_key(true),
            Control::Backspace => active.edit_key(false),
            Control::ArrowLeft => active.arrow_left(),
            Control::ArrowRight => active.arrow_right(),
            Control::Delete => active.delete_forward(),
            _ => unreachable!("only WebInput commands reach the host"),
        }
    }

    fn navigate(&self, view: View, page: split::BuiltinPage) -> bool {
        // Like history, this is a toolbar action: it never selects another
        // view or requires that web content itself has keyboard focus.
        if self.views().selected() != Some(view.slot)
            || self
                .visible_binding(view.slot)
                .is_none_or(|binding| binding.surface.view != view)
            || self
                .resize
                .as_ref()
                .is_some_and(|resize| resize.surface.view == view)
        {
            return false;
        }
        let path = match page {
            split::BuiltinPage::Start => "/",
            split::BuiltinPage::About => "/about",
        };
        let url = format!("http://127.0.0.1:{}{path}", self.port)
            .parse()
            .expect("own loopback port and built-in path");
        self.views().engine().navigate(url)
    }

    fn selected_surface(&self) -> Option<Surface> {
        if self.split {
            return None;
        }
        self.visible_binding(self.views().selected()?)
            .map(|binding| binding.surface)
    }

    fn retire_activation(&mut self, ticket: Ticket) {
        let mark = &mut self.reveal[index(ticket.mark.binding.surface.view.slot)];
        if *mark == Some(ticket.mark) {
            *mark = None;
        }
    }

    fn expire_activation(&mut self, now: Instant, output: &OutputPipe) -> io::Result<()> {
        if let Some(ticket) = self.activation.expire(now) {
            self.retire_activation(ticket);
            output.event(msg(self.session, Event::Rejected(ticket.request)))?;
        }
        Ok(())
    }

    fn request_activation_frame(
        &mut self,
        request: RequestId,
        activation: RequestId,
        target: Surface,
    ) -> io::Result<bool> {
        if self.resize.is_some()
            || self.selected_surface() != Some(target)
            || !self.activation.accepts(activation, target)
        {
            return Ok(false);
        }
        let slot = index(target.view.slot);
        let binding = self.bound[slot].expect("selected exact binding");
        self.visibility = self
            .visibility
            .checked_add(1)
            .ok_or_else(|| io::Error::other("AE02 visibility identity exhausted"))?;
        let mark = RevealMark {
            binding,
            visibility: self.visibility,
        };
        self.activation
            .begin(request, activation, mark, Instant::now(), RESIZE_LIMIT);
        self.reveal[slot] = Some(mark);
        Ok(true)
    }

    // Terminal replies share the bounded reliable event lane, never the frame
    // credits. A broken/full event lane terminates the session rather than
    // silently losing completion. No receipt is possible after transport EOF.
    fn progress_traversal(
        &mut self,
        output: &OutputPipe,
        supersedes: Option<View>,
    ) -> io::Result<()> {
        let Some(p) = self.traversal.as_ref() else {
            return Ok(());
        };
        let selected = self
            .views()
            .selected()
            .and_then(|slot| self.bound[index(slot)])
            .map(|b| b.surface.view);
        let Some(state) = traversal_state(
            p.view,
            selected,
            supersedes,
            Instant::now() >= p.until,
            p.receipt.processed(),
        ) else {
            return Ok(());
        };
        let page = PageEvent::traversal(p.view, p.request, state);
        self.traversal = None;
        output.event(msg(self.session, Event::Page(page)))
    }

    fn command(&mut self, packet: Message<Command>, output: &OutputPipe) -> io::Result<()> {
        let supersedes = match &packet.body {
            Command::History(_, view, _)
            | Command::Navigate(_, view, _)
            | Command::Change(_, Change::Reload(view)) => Some(*view),
            _ => None,
        };
        if let Command::Change(request, _)
        | Command::History(request, ..)
        | Command::TraverseAndReport(request, ..)
        | Command::Navigate(request, ..)
        | Command::QueryHistory(request, _)
        | Command::RequestActivationFrame { request, .. } = &packet.body
        {
            if !admit_request(self.request, &mut self.traversal, *request)? {
                return output.event(msg(self.session, Event::Rejected(*request)));
            }
            self.request = Some(*request);
        }
        self.progress_traversal(output, None)?;

        let event = match packet.body {
            Command::Change(request, change) => {
                let before = self.selected_surface();
                if self.change(change)? {
                    let after = self.selected_surface();
                    if let Some(ticket) = self.activation.changed(request, change, before, after) {
                        self.retire_activation(ticket);
                    }
                    Event::Applied(request)
                } else {
                    Event::Rejected(request)
                }
            }
            Command::RequestActivationFrame {
                request,
                activation,
                target,
            } => {
                if self.request_activation_frame(request, activation, target)? {
                    // The typed prefix and matching F are the only successful answer.
                    return Ok(());
                }
                Event::Rejected(request)
            }
            Command::TraverseAndReport(request, view, direction) => {
                if self.traversal.is_none()
                    && self.current(view)
                    && self.views().selected() == Some(view.slot)
                {
                    let until = Instant::now() + TRAVERSAL_LIMIT;
                    let direction = match direction {
                        split::HistoryDirection::Back => Direction::Back,
                        split::HistoryDirection::Forward => Direction::Forward,
                    };
                    if let Some(receipt) = self.views().engine().traverse_and_observe(direction) {
                        self.traversal = Some(PendingTraversal {
                            request,
                            view,
                            receipt,
                            until,
                        });
                        // A single terminal result, no artificial "Applied" completion.
                        return Ok(());
                    }
                }
                Event::Rejected(request)
            }
            Command::History(request, view, direction) => {
                // A toolbar action targets the visible selection, not the
                // current web keyboard focus. Never select a tab as a side effect.
                if !self.current(view) || self.views().selected() != Some(view.slot) {
                    Event::Rejected(request)
                } else {
                    let engine = self.views().engine();
                    match (direction, engine.history_availability()) {
                        (split::HistoryDirection::Back, Some(history)) if history.back => {
                            engine.go_back();
                            Event::Applied(request)
                        }
                        (split::HistoryDirection::Forward, Some(history)) if history.forward => {
                            engine.go_forward();
                            Event::Applied(request)
                        }
                        _ => Event::Rejected(request),
                    }
                }
            }
            Command::Navigate(request, view, page) => {
                if self.navigate(view, page) {
                    Event::Applied(request)
                } else {
                    Event::Rejected(request)
                }
            }
            Command::QueryHistory(request, target) => {
                let slot = target.view.slot;
                if self.resize.is_some()
                    || self.views().selected() != Some(slot)
                    || self
                        .visible_binding(slot)
                        .is_none_or(|binding| binding.surface != target)
                {
                    Event::Rejected(request)
                } else {
                    let availability = self.views().engine().history_availability().map_or(
                        split::HistoryAvailability::Unknown,
                        |history| split::HistoryAvailability::Known {
                            back: history.back,
                            forward: history.forward,
                        },
                    );
                    Event::Page(PageEvent::history(request, target, availability))
                }
            }
            Command::SetFocus(focus) => {
                let before = self.selected_surface();
                let event = self.focus(focus)?;
                if let Event::FocusConfirmed(focus) = event {
                    let after = self.selected_surface();
                    if let Some(ticket) = self.activation.focus_changed(before, after) {
                        self.retire_activation(ticket);
                    }
                    self.waiting_focus = Some(focus);
                }
                event
            }
            Command::Input(input) => {
                self.input(input);
                return Ok(());
            }
            Command::FrameAck(tag) => {
                let slot = index(tag.surface.view.slot);
                if let Some(lease) = &mut self.leases[slot]
                    && lease.key
                        == (FrameKey {
                            session: packet.session,
                            tag,
                        })
                {
                    lease.peer_ack = true;
                    self.try_release(slot);
                }
                return Ok(());
            }
        };
        self.progress_traversal(
            output,
            if matches!(event, Event::Applied(_)) {
                supersedes
            } else {
                None
            },
        )?;
        output.event(msg(self.session, event))
    }

    fn try_release(&mut self, slot: usize) {
        if let Some(lease) = &self.leases[slot]
            && lease.peer_ack
            && lease.writer_done
        {
            assert!(
                self.credits
                    .acknowledge(&msg(self.session, Command::FrameAck(lease.key.tag)))
            );
            self.leases[slot] = None;
        }
    }

    fn next_key(&self, surface: Surface) -> io::Result<FrameKey> {
        let i = index(surface.view.slot);
        let sequence = self.sequence[i]
            .checked_add(1)
            .and_then(FrameSequence::new)
            .ok_or_else(|| io::Error::other("AE02 frame sequence exhausted"))?;
        Ok(FrameKey {
            session: self.session,
            tag: FrameTag { surface, sequence },
        })
    }

    fn publish(&mut self, output: &OutputPipe, frame: Captured) -> io::Result<()> {
        let key = frame.key;
        let i = index(key.tag.surface.view.slot);
        self.sequence[i] = key.tag.sequence.get();
        self.leases[i] = Some(Lease {
            key,
            peer_ack: false,
            writer_done: false,
        });
        let binding = Binding {
            surface: key.tag.surface,
            extent: frame.extent,
        };
        output.frame(frame)?;
        self.published[i] = Some(binding);
        Ok(())
    }

    fn capture_resized(&mut self, output: &OutputPipe) -> io::Result<()> {
        let mut resize = self.resize.take().expect("pending resize");
        resize.remaining()?;
        debug_assert!(self.pending_reveal.iter().all(Option::is_none));
        if resize.reply.is_none() {
            let key = self.next_key(resize.surface)?;
            let extent = resize.extent;
            if let Err(error) = self.credits.reserve(key, extent) {
                if error.kind() == io::ErrorKind::WouldBlock {
                    self.resize = Some(resize);
                    return Ok(());
                }
                return Err(error);
            }
            // Account for the one asynchronous readback under the existing
            // budget. Until published it has no ACK-able output lease.
            let reply = FrameReply::default();
            let sink = Rc::clone(&reply);
            if !self
                .views()
                .request_ready_screenshot(resize.surface.view.slot, key, extent, sink)
            {
                return Err(io::Error::other("AE02 view cannot capture resize"));
            }
            resize.reply = Some(reply);
        }
        self.views()
            .paint_pending_screenshot(resize.surface.view.slot)?;
        let completed = resize
            .reply
            .as_ref()
            .and_then(|reply| reply.borrow_mut().take());
        if let Some(frame) = completed {
            // Publish the exact pixels that passed Servo's screenshot fence.
            self.publish(output, frame?)
        } else {
            self.resize = Some(resize);
            Ok(())
        }
    }

    fn start_reveal(&mut self, output: &OutputPipe, mark: RevealMark) -> io::Result<()> {
        let Binding { surface, extent } = mark.binding;
        let slot = surface.view.slot;
        let i = index(slot);
        if self.visible_binding(slot) != Some(mark.binding) {
            self.reveal[i] = None;
            return Ok(());
        }
        let key = self.next_key(surface)?;
        if let Err(error) = self.credits.check(key, extent) {
            return if error.kind() == io::ErrorKind::WouldBlock {
                Ok(())
            } else {
                Err(error)
            };
        }
        // No visible lease or sequence exists yet. The active readback owns
        // buffer capacity in pending_reveal until Servo returns or drops it.
        let reply = FrameReply::default();
        if !self
            .views()
            .request_ready_screenshot(surface.view.slot, key, extent, Rc::clone(&reply))
        {
            return Err(io::Error::other(
                "AE02 re-show could not request its first frame",
            ));
        }
        debug_assert!(self.pending_reveal[i].is_none());
        self.pending_reveal[i] = Some(PendingReveal::new(
            mark,
            Instant::now(),
            RESIZE_LIMIT,
            reply,
        ));
        self.progress_reveal(output, slot)
    }

    fn progress_reveal(&mut self, output: &OutputPipe, slot: Slot) -> io::Result<()> {
        let now = Instant::now();
        self.expire_activation(now, output)?;
        let i = index(slot);
        let Some(mut pending) = self.pending_reveal[i].take() else {
            return Ok(());
        };
        let binding = pending.mark.binding;
        let retained = self.bound[i] == Some(binding);
        let visible = self.visible_binding(slot);
        match pending.advance(now, visible, self.reveal[i], |publishing| {
            if publishing {
                self.views().paint_pending_screenshot(slot)
            } else if retained {
                // No route change, public readback or presentation: let only
                // the retained offscreen WebView retire its old Servo request.
                self.views().drain_cancelled_screenshot(slot)
            } else {
                Ok(())
            }
        })? {
            RevealStep::Ready(frame) => {
                self.expire_activation(Instant::now(), output)?;
                if self.reveal[i] != Some(pending.mark) {
                    return Ok(());
                }
                let mut frame = frame?;
                if let Some(ticket) = self.activation.complete(pending.mark) {
                    if frame.key.session != self.session
                        || frame.key.tag.surface != pending.mark.binding.surface
                        || frame.extent != pending.mark.binding.extent
                    {
                        return Err(io::Error::other(
                            "AE02 activation readback changed its exact binding",
                        ));
                    }
                    frame.activation = Some((ticket.request, ticket.activation));
                }
                self.credits.reserve(frame.key, frame.extent)?;
                self.publish(output, frame)?;
                self.reveal[i] = None;
            }
            RevealStep::Retired => {}
            RevealStep::Pending => self.pending_reveal[i] = Some(pending),
            RevealStep::Quarantined => {
                let _ = writeln!(
                    io::stderr(),
                    "AE02: cancelled re-show readback did not settle; its capacity remains occupied"
                );
                self.pending_reveal[i] = Some(pending);
            }
            RevealStep::Lost => {
                return Err(io::Error::other(
                    "AE02 re-show lost its first frame request",
                ));
            }
            RevealStep::Expired => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "AE02 re-show did not resolve its frame fence",
                ));
            }
        }
        Ok(())
    }

    fn capture(&mut self, output: &OutputPipe, slot: Slot) -> io::Result<()> {
        if self
            .resize
            .as_ref()
            .is_some_and(|resize| resize.surface.view.slot == slot)
        {
            return self.capture_resized(output);
        }
        let i = index(slot);
        let Some(binding) = self.bound[i] else {
            return Ok(());
        };
        if blocks_frame(
            &self.pending_reveal,
            binding,
            self.credits.in_flight_bytes(),
            self.frame_bytes.get(),
        ) {
            // An unpublished readback owns its slot even after cancellation.
            // A free peer can still use the remaining part of the byte budget.
            return Ok(());
        }
        if let Some(mark) = self.reveal[i] {
            if self.resize.is_none() {
                return self.start_reveal(output, mark);
            }
            return Ok(());
        }
        let Binding { surface, extent } = binding;
        let key = self.next_key(surface)?;
        if let Err(error) = self.credits.check(key, extent) {
            return if error.kind() == io::ErrorKind::WouldBlock {
                Ok(())
            } else {
                Err(error)
            };
        }
        // Never read back a frame to wait in a queue. Servo coalesces its own
        // ready notification while this slot or the shared budget is busy.
        let Some(pixels) = self.views_mut().pixels(slot, extent)? else {
            return Ok(());
        };
        if pixels.len() != extent.rgba_bytes() {
            return Err(io::Error::other("AE02 software frame byte count changed"));
        }
        self.credits.reserve(key, extent)?;
        self.publish(
            output,
            Captured {
                key,
                extent,
                pixels,
                activation: None,
            },
        )
    }

    fn page_event(&self, view: View, event: ServoEvent) -> io::Result<Option<Message<Event>>> {
        let (field, text) = match event {
            ServoEvent::Title(title) => (PageField::Title, title.unwrap_or_default()),
            ServoEvent::Url(url) => {
                if url.scheme() != "http"
                    || url.host_str() != Some("127.0.0.1")
                    || url.port_or_known_default() != Some(self.port.get())
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err(io::Error::other("AE02 received a non-local page URL"));
                }
                (PageField::Url, url.to_string())
            }
            ServoEvent::Load(load) => (PageField::Load, format!("{load:?}")),
            ServoEvent::Cursor(cursor) => (PageField::Cursor, format!("{cursor:?}")),
            ServoEvent::PageZoom(_) => return Ok(None),
            ServoEvent::Error(_) => {
                return Err(io::Error::other("Servo reported a local page error"));
            }
        };
        let event = Event::Page(PageEvent::new(view, field, text)?);
        Ok(Some(msg(self.session, event)))
    }

    fn serve(&mut self, input: &mut InputPipe, output: &OutputPipe) -> io::Result<()> {
        loop {
            let (written, focus) = output.observe()?;
            for key in written.into_iter().flatten() {
                let i = index(key.tag.surface.view.slot);
                if let Some(lease) = &mut self.leases[i]
                    && lease.key == key
                {
                    lease.writer_done = true;
                    self.try_release(i);
                }
            }
            if self.waiting_focus == focus {
                self.waiting_focus = None;
            }

            let mut processed = 0;
            while self.waiting_focus.is_none() && processed < QUEUE_LIMIT {
                match input.commands.try_recv() {
                    Ok(command) => {
                        processed += 1;
                        self.command(command, output)?;
                    }
                    Err(TryRecvError::Disconnected) => return input.end(),
                    Err(TryRecvError::Empty) => break,
                }
            }

            let events = self.views_mut().tick()?;
            self.progress_traversal(output, None)?;
            for slot in SLOTS {
                self.progress_reveal(output, slot)?;
            }
            for (slot, events) in SLOTS.into_iter().zip(events) {
                if let Some(binding) = self.bound[index(slot)] {
                    for event in events {
                        if let Some(event) = self.page_event(binding.surface.view, event)? {
                            output.event(event)?;
                        }
                    }
                }
                self.capture(output, slot)?;
            }

            let mut wait = input.wait_limit()?.min(output.wait_limit()?);
            if let Some(pending) = &self.traversal {
                wait = wait.min(pending.until.saturating_duration_since(Instant::now()));
            }
            if let Some(resize) = &self.resize {
                wait = wait.min(resize.remaining()?);
            }
            let now = Instant::now();
            if let Some(remaining) = self.activation.remaining(now) {
                wait = wait.min(remaining);
            }
            if let Some(remaining) = self
                .pending_reveal
                .iter()
                .flatten()
                .filter_map(|readback| readback.next_wake(now))
                .min()
            {
                wait = wait.min(remaining);
            }
            // A coalesced wake is enough while the command lane has work; do
            // not wait for a new wake after deliberately yielding a full batch.
            if processed < QUEUE_LIMIT {
                self.views().engine().wait(wait);
            }
        }
    }

    fn shutdown(mut self) {
        // EOF, broken output or protocol error: revoke before native teardown.
        self.traversal = None;
        if let Some(views) = self.views.take() {
            views.shutdown();
        }
    }
}

#[cfg(test)]
mod traversal_lifecycle_tests {
    use super::*;
    use split::TraversalState::*;
    #[test]
    fn outstanding_id_cannot_be_rejected_as_an_unrelated_duplicate() {
        let one = RequestId::new(1).unwrap();
        let two = RequestId::new(2).unwrap();
        let three = RequestId::new(3).unwrap();
        let view = View {
            slot: Slot::A,
            generation: BindingGeneration::new(1).unwrap(),
        };
        let observed = std::rc::Rc::new(std::cell::Cell::new(false));
        let late_callback = std::rc::Rc::downgrade(&observed);
        let mut wait = Some(PendingTraversal {
            request: one,
            view,
            receipt: observed,
            until: Instant::now(),
        });
        assert!(!admit_request(Some(two), &mut wait, two).unwrap());
        assert!(admit_request(Some(two), &mut wait, three).unwrap());
        assert!(late_callback.upgrade().is_some());
        assert_eq!(
            admit_request(Some(two), &mut wait, one).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(wait.is_none());
        assert!(late_callback.upgrade().is_none());
        // A fresh session may start its own ID space, not recover the dead receiver.
        assert!(admit_request(None, &mut wait, one).unwrap());
        assert!(late_callback.upgrade().is_none());
    }
    #[test]
    fn exact_owner_retirement_supersession_and_deadline() {
        let a = View {
            slot: Slot::A,
            generation: BindingGeneration::new(1).unwrap(),
        };
        let b = View { slot: Slot::B, ..a };
        let reopen = View {
            generation: BindingGeneration::new(2).unwrap(),
            ..a
        };
        for foreign in [None, Some(b), Some(reopen)] {
            assert_eq!(
                traversal_state(a, foreign, None, false, true),
                Some(Retired)
            );
        }
        assert_eq!(
            traversal_state(a, Some(a), Some(a), false, true),
            Some(Retired)
        );
        assert_eq!(traversal_state(a, Some(a), Some(b), false, false), None);
        assert_eq!(
            traversal_state(a, Some(a), None, true, true),
            Some(Unconfirmed)
        );
        assert_eq!(
            traversal_state(a, Some(a), None, false, true),
            Some(Processed)
        );
        assert_eq!(
            traversal_state(reopen, Some(reopen), Some(a), false, false),
            None
        );
    }
}
