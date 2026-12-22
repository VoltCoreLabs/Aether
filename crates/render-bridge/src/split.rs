//! Opt-in AE02 for two local surfaces. Nothing here changes or autodetects AE01.
//!
//! A peer writes AE02 LF and its little-endian u64 session ID; the other peer
//! echoes both before exchanging records. Each record is tag:u8, payload
//! length:u32, session:u64, then payload. Integers and f32 bits are LE. Frame
//! payloads are slot:u8, binding generation:u64, size generation:u64,
//! sequence:u64, width:u32, height:u32, then packed RGBA8 without channel swap.
//! Slot bytes 1 and 2 mean A and B. IDs are nonzero. After any read error the
//! transport must close rather than try to resynchronize inside a payload.
//!
//! Frame credit is for outstanding wire pixels, not the memory of Servo or the
//! displayed GPU textures. The adapter supplies the byte and queue limits,
//! applies view/resize changes, and checks current generations before painting.
//! A resize receipt confirms the request, not the document's final layout.
//! Stamp only pixels actually captured for that surface/size, never pixels
//! retagged from an earlier size. A later adapter must verify the live result.
//!
//! A matching host may answer an explicit ActivationFrame query with a typed
//! prefix immediately followed by its exact F record in the same writer item.
//! Absence, truncation or a different next record fails the compound read. This
//! confirms producer readback only, not OS presentation or document layout.

use crate::control::{Control, MAX_PAGE_ZOOM, MIN_PAGE_ZOOM};
use std::io::{self, Read, Write};
use std::num::{NonZeroU64, NonZeroUsize};
use std::sync::mpsc::{self, Receiver, SyncSender};

const MAGIC: &[u8; 5] = b"AE02\n";
const HEADER_BYTES: usize = 1 + 4 + 8;
const VIEW_BYTES: usize = 1 + 8;
const SURFACE_BYTES: usize = VIEW_BYTES + 8;
const FRAME_TAG_BYTES: usize = SURFACE_BYTES + 8;
const FRAME_META_BYTES: usize = FRAME_TAG_BYTES + 4 + 4;
const MAX_COMMAND_BYTES: usize = SURFACE_BYTES + 8 + 13; // routed input
const MAX_PAGE_TEXT: usize = crate::MAX_EVENT_BYTES - VIEW_BYTES - 1;
const HISTORY_PAGE_FIELD: u8 = 5;
const ACTIVATION_PAGE_FIELD: u8 = 6;
const TRAVERSAL_PAGE_FIELD: u8 = 7;

macro_rules! id {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub struct $name(NonZeroU64);

        impl $name {
            pub const fn new(value: u64) -> Option<Self> {
                match NonZeroU64::new(value) {
                    Some(value) => Some(Self(value)),
                    None => None,
                }
            }

            pub const fn get(self) -> u64 {
                self.0.get()
            }
        }
    };
}

id!(SessionId);
id!(BindingGeneration);
id!(SizeGeneration);
id!(FrameSequence);
id!(FocusGeneration);
id!(RequestId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }

    fn from_wire(raw: u8) -> io::Result<Self> {
        match raw {
            1 => Ok(Self::A),
            2 => Ok(Self::B),
            _ => Err(invalid("unknown AE02 slot")),
        }
    }

    fn wire(self) -> u8 {
        match self {
            Self::A => 1,
            Self::B => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct View {
    pub slot: Slot,
    pub generation: BindingGeneration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Surface {
    pub view: View,
    pub size: SizeGeneration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameTag {
    pub surface: Surface,
    /// Strictly increasing for this slot, across binding and size changes.
    pub sequence: FrameSequence,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameKey {
    pub session: SessionId,
    pub tag: FrameTag,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Extent {
    width: u32,
    height: u32,
}

impl Extent {
    pub fn new(width: u32, height: u32) -> Option<Self> {
        crate::frame_pixel_bytes(width, height)?;
        Some(Self { width, height })
    }

    pub fn width(self) -> u32 {
        self.width
    }

    pub fn height(self) -> u32 {
        self.height
    }

    pub fn rgba_bytes(self) -> usize {
        // Only validated dimensions can construct Extent.
        crate::frame_pixel_bytes(self.width, self.height).expect("validated extent")
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    extent: Extent,
    scale: f32,
}

impl Viewport {
    pub fn new(extent: Extent, scale: f32) -> Option<Self> {
        (0.5..=4.0)
            .contains(&scale)
            .then_some(Self { extent, scale })
    }

    pub fn extent(self) -> Extent {
        self.extent
    }

    pub fn scale(self) -> f32 {
        self.scale
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Focus {
    pub generation: FocusGeneration,
    pub target: Option<View>,
}

/// Only pointer and keyboard controls can enter this record. Legacy navigation,
/// visibility, resize and focus controls cannot bypass the routed AE02 commands.
#[derive(Clone, Debug, PartialEq)]
pub struct WebInput(Control);

impl WebInput {
    pub fn new(control: Control) -> io::Result<Self> {
        let valid = match control {
            Control::Pointer(tag, x, y, delta) => {
                let side = crate::MAX_FRAME_SIDE as f32;
                (0.0..side).contains(&x)
                    && (0.0..side).contains(&y)
                    && match tag {
                        b'M' | b'D' | b'U' => delta == 0.,
                        b'W' => delta.is_finite(),
                        _ => false,
                    }
            }
            Control::Text(c) => !c.is_control(),
            Control::Enter
            | Control::Backspace
            | Control::ArrowLeft
            | Control::ArrowRight
            | Control::Delete => true,
            _ => false,
        };
        if !valid {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not AE02 web input",
            ));
        }
        Ok(Self(control))
    }

    pub fn into_control(self) -> Control {
        self.0
    }

    fn read(bytes: [u8; 13]) -> io::Result<Self> {
        let control = Control::decode(bytes).ok_or_else(|| invalid("invalid AE02 input"))?;
        let input = Self::new(control).map_err(|_| invalid("not AE02 web input"))?;
        // Reject nonzero reserved bytes even if an older decoder ignores them.
        if input.0.encode()? != bytes {
            return Err(invalid("noncanonical AE02 input"));
        }
        Ok(input)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoutedInput {
    pub surface: Surface,
    pub focus: FocusGeneration,
    pub input: WebInput,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Open(View),
    Close(View),
    Select(View),
    SetSplit(bool),
    Resize(Surface, Viewport),
    /// Reload in place on a matching host, which must support this command.
    /// Applied acknowledges dispatch, not a completed load.
    Reload(View),
    /// Set the zoom on the exact active viewport with a matching host.
    /// Applied confirms the zoom setter, not a new layout or painted frame.
    PageZoom(Surface, u16),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryDirection {
    Back,
    Forward,
}

/// A compiled-in page at this host's own local origin. The wire carries
/// no URL, authority, path, query, or fragment supplied by the client.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinPage {
    Start,
    About,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Change(RequestId, Change),
    /// Dispatch history for the selected binding. Shares the Change request
    /// order; Applied is not a completed navigation or a painted frame.
    History(RequestId, View, HistoryDirection),
    /// Matching hosts only. Exactly one solicited terminal receipt on a live
    /// session, or Rejected before dispatch. Not a commit or proof of a move.
    TraverseAndReport(RequestId, View, HistoryDirection),
    /// Navigate the selected binding on a matching host. Applied means
    /// dispatched, not committed or painted; use that view's Page events.
    Navigate(RequestId, View, BuiltinPage),
    /// Read the owning, visible selection's history on a matching host.
    /// One typed PageField::History report (or Rejected); never a subscription.
    QueryHistory(RequestId, Surface),
    /// On a matching host, pull one fenced frame for an already applied
    /// selection or close fallback. No reply is sent without this opt-in.
    RequestActivationFrame {
        request: RequestId,
        activation: RequestId,
        target: Surface,
    },
    SetFocus(Focus),
    Input(RoutedInput),
    FrameAck(FrameTag),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryAvailability {
    Unknown,
    Known { back: bool, forward: bool },
}

impl HistoryAvailability {
    fn wire(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::Known { back, forward } => 1 + u8::from(back) + 2 * u8::from(forward),
        }
    }

    fn from_wire(raw: u8) -> io::Result<Self> {
        match raw {
            0 => Ok(Self::Unknown),
            1..=4 => {
                let flags = raw - 1;
                Ok(Self::Known {
                    back: flags & 1 != 0,
                    forward: flags & 2 != 0,
                })
            }
            _ => Err(invalid("invalid AE02 history availability")),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryReport {
    pub request: RequestId,
    pub size: SizeGeneration,
    pub availability: HistoryAvailability,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActivationFrame {
    pub request: RequestId,
    pub activation: RequestId,
    pub size: SizeGeneration,
    pub sequence: FrameSequence,
}

impl ActivationFrame {
    pub fn frame_tag(self, view: View) -> FrameTag {
        FrameTag {
            surface: Surface {
                view,
                size: self.size,
            },
            sequence: self.sequence,
        }
    }
}

/// Whether the host observed the exact native traversal completion. An
/// out-of-range traversal can complete without moving to another document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TraversalState {
    Processed,
    /// The owner retired its wait, not necessarily the actual Servo operation.
    Retired,
    /// The terminal observation could not be established within its budget.
    Unconfirmed,
}
impl TraversalState {
    fn wire(self) -> u8 {
        match self {
            Self::Processed => 0,
            Self::Retired => 1,
            Self::Unconfirmed => 2,
        }
    }
    fn from_wire(raw: u8) -> io::Result<Self> {
        match raw {
            0 => Ok(Self::Processed),
            1 => Ok(Self::Retired),
            2 => Ok(Self::Unconfirmed),
            _ => Err(invalid("invalid traversal result")),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageField {
    Title,
    Url,
    Load,
    Cursor,
    History(HistoryReport),
    Traversal(RequestId, TraversalState),
    ActivationFrame(ActivationFrame),
}

impl PageField {
    fn wire(self) -> u8 {
        match self {
            Self::Title => 1,
            Self::Url => 2,
            Self::Load => 3,
            Self::Cursor => 4,
            Self::History(_) => HISTORY_PAGE_FIELD,
            Self::Traversal(..) => TRAVERSAL_PAGE_FIELD,
            Self::ActivationFrame(_) => ACTIVATION_PAGE_FIELD,
        }
    }

    fn from_wire(raw: u8) -> io::Result<Self> {
        match raw {
            1 => Ok(Self::Title),
            2 => Ok(Self::Url),
            3 => Ok(Self::Load),
            4 => Ok(Self::Cursor),
            _ => Err(invalid("unknown AE02 page field")),
        }
    }
}

/// Display metadata, not permission to navigate or trust an origin.
#[derive(Clone, Eq, PartialEq)]
pub struct PageEvent {
    pub view: View,
    pub field: PageField,
    text: Box<str>,
}

impl std::fmt::Debug for PageEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A URL or title may contain private browsing data.
        f.debug_struct("PageEvent")
            .field("view", &self.view)
            .field("field", &self.field)
            .finish_non_exhaustive()
    }
}

impl PageEvent {
    pub fn new(view: View, field: PageField, text: String) -> io::Result<Self> {
        if matches!(
            field,
            PageField::History(_) | PageField::Traversal(..) | PageField::ActivationFrame(_)
        ) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "use a typed AE02 report",
            ));
        }
        if text.len() > MAX_PAGE_TEXT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "AE02 page event exceeds the limit",
            ));
        }
        Ok(Self {
            view,
            field,
            text: text.into_boxed_str(),
        })
    }

    pub fn history(request: RequestId, target: Surface, availability: HistoryAvailability) -> Self {
        Self {
            view: target.view,
            field: PageField::History(HistoryReport {
                request,
                size: target.size,
                availability,
            }),
            text: Box::default(),
        }
    }

    pub fn activation_frame(request: RequestId, activation: RequestId, tag: FrameTag) -> Self {
        Self {
            view: tag.surface.view,
            field: PageField::ActivationFrame(ActivationFrame {
                request,
                activation,
                size: tag.surface.size,
                sequence: tag.sequence,
            }),
            text: Box::default(),
        }
    }

    pub fn traversal(view: View, request: RequestId, state: TraversalState) -> Self {
        Self {
            view,
            field: PageField::Traversal(request, state),
            text: Box::default(),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// Reply to a single change; it is not a new presentation or layout proof.
    Applied(RequestId),
    Rejected(RequestId),
    FocusConfirmed(Focus),
    FocusRejected(FocusGeneration),
    Page(PageEvent),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message<T> {
    pub session: SessionId,
    pub body: T,
}

pub struct Frame {
    key: FrameKey,
    extent: Extent,
    rgba: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A diagnostic needs the route and dimensions, never page pixels.
        f.debug_struct("Frame")
            .field("key", &self.key)
            .field("extent", &self.extent)
            .finish_non_exhaustive()
    }
}

impl Frame {
    pub fn key(&self) -> FrameKey {
        self.key
    }

    pub fn extent(&self) -> Extent {
        self.extent
    }

    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba
    }
}

#[derive(Debug)]
pub enum HostPacket {
    Event(Message<Event>),
    Frame(Frame),
}

/// These lanes never carry RGBA. If a sender uses try_send and the lane is full,
/// it gets its original message back; critical controls are not dropped here.
pub fn command_channel(
    max_items: NonZeroUsize,
) -> (SyncSender<Message<Command>>, Receiver<Message<Command>>) {
    mpsc::sync_channel(max_items.get())
}

pub fn event_channel(
    max_items: NonZeroUsize,
) -> (SyncSender<Message<Event>>, Receiver<Message<Event>>) {
    mpsc::sync_channel(max_items.get())
}

pub fn write_hello(out: &mut impl Write, session: SessionId) -> io::Result<()> {
    out.write_all(MAGIC)?;
    out.write_all(&session.get().to_le_bytes())
}

pub fn read_hello(input: &mut impl Read) -> io::Result<SessionId> {
    let mut magic = [0; MAGIC.len()];
    input.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(invalid("expected explicit AE02 handshake"));
    }
    let mut id = [0; 8];
    input.read_exact(&mut id)?;
    SessionId::new(u64::from_le_bytes(id)).ok_or_else(|| invalid("zero AE02 session"))
}

pub fn write_command(out: &mut impl Write, packet: &Message<Command>) -> io::Result<()> {
    let mut body = Vec::new();
    let tag = match &packet.body {
        Command::Change(request, change) => {
            push_id(&mut body, request.get());
            match change {
                Change::Open(view) | Change::Close(view) | Change::Select(view) => {
                    push_view(&mut body, *view);
                    match change {
                        Change::Open(_) => b'o',
                        Change::Close(_) => b'c',
                        _ => b's',
                    }
                }
                Change::Reload(view) => {
                    push_view(&mut body, *view);
                    b'l'
                }
                Change::PageZoom(surface, percent) => {
                    if !(MIN_PAGE_ZOOM..=MAX_PAGE_ZOOM).contains(percent) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "invalid AE02 zoom",
                        ));
                    }
                    push_surface(&mut body, *surface);
                    body.extend_from_slice(&percent.to_le_bytes());
                    b'z'
                }
                Change::SetSplit(enabled) => {
                    body.push(u8::from(*enabled));
                    b'p'
                }
                Change::Resize(surface, viewport) => {
                    push_surface(&mut body, *surface);
                    push_extent(&mut body, viewport.extent);
                    body.extend_from_slice(&viewport.scale.to_le_bytes());
                    b'r'
                }
            }
        }
        Command::History(request, view, direction)
        | Command::TraverseAndReport(request, view, direction) => {
            push_id(&mut body, request.get());
            push_view(&mut body, *view);
            body.push(match direction {
                HistoryDirection::Back => 0,
                HistoryDirection::Forward => 1,
            });
            if matches!(&packet.body, Command::History(..)) {
                b'h'
            } else {
                b't'
            }
        }
        Command::Navigate(request, view, page) => {
            push_id(&mut body, request.get());
            push_view(&mut body, *view);
            body.push(match page {
                BuiltinPage::Start => 0,
                BuiltinPage::About => 1,
            });
            b'n'
        }
        Command::QueryHistory(request, target) => {
            push_id(&mut body, request.get());
            push_surface(&mut body, *target);
            b'q'
        }
        Command::RequestActivationFrame {
            request,
            activation,
            target,
        } => {
            push_id(&mut body, request.get());
            push_id(&mut body, activation.get());
            push_surface(&mut body, *target);
            b'v'
        }
        Command::SetFocus(focus) => {
            push_focus(&mut body, *focus);
            b'g'
        }
        Command::Input(input) => {
            push_surface(&mut body, input.surface);
            push_id(&mut body, input.focus.get());
            body.extend_from_slice(&input.input.0.encode()?);
            b'i'
        }
        Command::FrameAck(ack) => {
            body.extend_from_slice(&frame_tag_bytes(*ack));
            b'a'
        }
    };
    write_header(out, tag, body.len(), packet.session)?;
    out.write_all(&body)
}

pub fn read_command(
    input: &mut impl Read,
    session: SessionId,
) -> io::Result<Option<Message<Command>>> {
    let Some((tag, len)) = read_header(input, session)? else {
        return Ok(None);
    };
    let mut storage = [0; MAX_COMMAND_BYTES];
    let mut body = read_body(input, &mut storage, len)?;
    let command = match tag {
        b'o' | b'c' | b's' | b'p' | b'r' | b'l' | b'z' => {
            let request = body.request()?;
            let change = match tag {
                b'o' => Change::Open(body.view()?),
                b'c' => Change::Close(body.view()?),
                b's' => Change::Select(body.view()?),
                b'p' => Change::SetSplit(body.boolean()?),
                b'l' => Change::Reload(body.view()?),
                b'z' => {
                    let surface = body.surface()?;
                    let percent = u16::from_le_bytes(body.take()?);
                    if !(MIN_PAGE_ZOOM..=MAX_PAGE_ZOOM).contains(&percent) {
                        return Err(invalid("invalid AE02 zoom"));
                    }
                    Change::PageZoom(surface, percent)
                }
                _ => Change::Resize(
                    body.surface()?,
                    Viewport::new(body.extent()?, f32::from_le_bytes(body.take()?))
                        .ok_or_else(|| invalid("invalid AE02 scale"))?,
                ),
            };
            Command::Change(request, change)
        }
        b'h' | b't' => {
            let request = body.request()?;
            let view = body.view()?;
            let direction = match body.take::<1>()?[0] {
                0 => HistoryDirection::Back,
                1 => HistoryDirection::Forward,
                _ => return Err(invalid("invalid AE02 history direction")),
            };
            if tag == b'h' {
                Command::History(request, view, direction)
            } else {
                Command::TraverseAndReport(request, view, direction)
            }
        }
        b'n' => {
            let request = body.request()?;
            let view = body.view()?;
            let page = match body.take::<1>()?[0] {
                0 => BuiltinPage::Start,
                1 => BuiltinPage::About,
                _ => return Err(invalid("invalid AE02 built-in page")),
            };
            Command::Navigate(request, view, page)
        }
        b'q' => Command::QueryHistory(body.request()?, body.surface()?),
        b'v' => Command::RequestActivationFrame {
            request: body.request()?,
            activation: body.request()?,
            target: body.surface()?,
        },
        b'g' => Command::SetFocus(body.focus()?),
        b'i' => Command::Input(RoutedInput {
            surface: body.surface()?,
            focus: body.focus_generation()?,
            input: WebInput::read(body.take()?)?,
        }),
        b'a' => Command::FrameAck(body.frame_tag()?),
        _ => return Err(invalid("unknown AE02 command")),
    };
    body.finish()?;
    Ok(Some(Message {
        session,
        body: command,
    }))
}

pub fn write_event(out: &mut impl Write, packet: &Message<Event>) -> io::Result<()> {
    let mut body = Vec::new();
    let tag = match &packet.body {
        Event::Applied(request) => {
            push_id(&mut body, request.get());
            b'A'
        }
        Event::Rejected(request) => {
            push_id(&mut body, request.get());
            b'J'
        }
        Event::FocusConfirmed(focus) => {
            push_focus(&mut body, *focus);
            b'G'
        }
        Event::FocusRejected(generation) => {
            push_id(&mut body, generation.get());
            b'K'
        }
        Event::Page(event) => {
            push_view(&mut body, event.view);
            body.push(event.field.wire());
            if let PageField::History(report) = event.field {
                if !event.text.is_empty() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "history report is not text",
                    ));
                }
                push_id(&mut body, report.request.get());
                push_id(&mut body, report.size.get());
                body.push(report.availability.wire());
            } else if let PageField::Traversal(request, state) = event.field {
                if !event.text.is_empty() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "traversal receipt is not text",
                    ));
                }
                push_id(&mut body, request.get());
                body.push(state.wire());
            } else if let PageField::ActivationFrame(report) = event.field {
                if !event.text.is_empty() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "activation frame report is not text",
                    ));
                }
                push_id(&mut body, report.request.get());
                push_id(&mut body, report.activation.get());
                push_id(&mut body, report.size.get());
                push_id(&mut body, report.sequence.get());
            } else {
                body.extend_from_slice(event.text.as_bytes());
            }
            b'E'
        }
    };
    write_header(out, tag, body.len(), packet.session)?;
    out.write_all(&body)
}

pub fn write_frame(
    out: &mut impl Write,
    credits: &mut FrameCredits,
    key: FrameKey,
    extent: Extent,
    rgba: &[u8],
) -> io::Result<()> {
    if rgba.len() != extent.rgba_bytes() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "AE02 RGBA length mismatch",
        ));
    }
    credits.check(key, extent)?;
    let mut meta = [0; FRAME_META_BYTES];
    meta[..FRAME_TAG_BYTES].copy_from_slice(&frame_tag_bytes(key.tag));
    meta[FRAME_TAG_BYTES..FRAME_TAG_BYTES + 4].copy_from_slice(&extent.width.to_le_bytes());
    meta[FRAME_TAG_BYTES + 4..].copy_from_slice(&extent.height.to_le_bytes());
    write_header(out, b'F', FRAME_META_BYTES + rgba.len(), key.session)?;
    out.write_all(&meta)?;
    out.write_all(rgba)?;
    credits.record(key, extent);
    Ok(())
}

pub fn read_host_packet(
    input: &mut impl Read,
    credits: &mut FrameCredits,
) -> io::Result<Option<HostPacket>> {
    let session = credits.session;
    let Some((tag, len)) = read_header(input, session)? else {
        return Ok(None);
    };
    if tag == b'F' {
        return read_frame(input, credits, len).map(|frame| Some(HostPacket::Frame(frame)));
    }

    let mut storage = [0; crate::MAX_EVENT_BYTES];
    let mut body = read_body(input, &mut storage, len)?;
    let event = match tag {
        b'A' => Event::Applied(body.request()?),
        b'J' => Event::Rejected(body.request()?),
        b'G' => Event::FocusConfirmed(body.focus()?),
        b'K' => Event::FocusRejected(body.focus_generation()?),
        b'E' => {
            let view = body.view()?;
            let field = body.take::<1>()?[0];
            if field == HISTORY_PAGE_FIELD {
                let request = body.request()?;
                let size = SizeGeneration::new(body.number()?)
                    .ok_or_else(|| invalid("zero AE02 size generation"))?;
                let availability = HistoryAvailability::from_wire(body.take::<1>()?[0])?;
                Event::Page(PageEvent::history(
                    request,
                    Surface { view, size },
                    availability,
                ))
            } else if field == TRAVERSAL_PAGE_FIELD {
                Event::Page(PageEvent::traversal(
                    view,
                    body.request()?,
                    TraversalState::from_wire(body.take::<1>()?[0])?,
                ))
            } else if field == ACTIVATION_PAGE_FIELD {
                let request = body.request()?;
                let activation = body.request()?;
                let size = SizeGeneration::new(body.number()?)
                    .ok_or_else(|| invalid("zero AE02 size generation"))?;
                let sequence = FrameSequence::new(body.number()?)
                    .ok_or_else(|| invalid("zero AE02 frame sequence"))?;
                Event::Page(PageEvent::activation_frame(
                    request,
                    activation,
                    FrameTag {
                        surface: Surface { view, size },
                        sequence,
                    },
                ))
            } else {
                let field = PageField::from_wire(field)?;
                let text = std::str::from_utf8(std::mem::take(&mut body.0))
                    .map_err(|_| invalid("AE02 page event is not UTF-8"))?;
                Event::Page(PageEvent::new(view, field, text.to_owned())?)
            }
        }
        _ => return Err(invalid("unknown AE02 host event")),
    };
    body.finish()?;
    Ok(Some(HostPacket::Event(Message {
        session,
        body: event,
    })))
}

/// Consume the next F after a typed activation prefix. On error the caller
/// must close the stream, without acknowledging an unvalidated frame.
pub fn read_activation_pixels(
    input: &mut impl Read,
    credits: &mut FrameCredits,
    prefix: &Message<Event>,
) -> io::Result<Frame> {
    let Event::Page(page) = &prefix.body else {
        return Err(invalid("expected AE02 activation frame prefix"));
    };
    let PageField::ActivationFrame(report) = page.field else {
        return Err(invalid("expected AE02 activation frame prefix"));
    };
    if prefix.session != credits.session {
        return Err(invalid("unexpected AE02 activation session"));
    }
    let (tag, len) = read_header(input, credits.session)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "missing AE02 activation frame",
        )
    })?;
    if tag != b'F' {
        return Err(invalid(
            "activation prefix was not followed by its AE02 frame",
        ));
    }
    let frame = read_frame(input, credits, len)?;
    if frame.key.tag != report.frame_tag(page.view) {
        return Err(invalid(
            "AE02 activation key differs from its following frame",
        ));
    }
    Ok(frame)
}

fn read_frame(input: &mut impl Read, credits: &mut FrameCredits, len: usize) -> io::Result<Frame> {
    let pixels = len
        .checked_sub(FRAME_META_BYTES)
        .filter(|&bytes| {
            (crate::BYTES_PER_PIXEL..=crate::MAX_FRAME_PAYLOAD - crate::FRAME_DIMENSIONS_LEN)
                .contains(&bytes)
        })
        .ok_or_else(|| invalid("invalid AE02 frame length"))?;
    let mut storage = [0; FRAME_META_BYTES];
    let mut body = read_body(input, &mut storage, FRAME_META_BYTES)?;
    let key = FrameKey {
        session: credits.session,
        tag: body.frame_tag()?,
    };
    let extent = body.extent()?;
    body.finish()?;
    if extent.rgba_bytes() != pixels {
        return Err(invalid("AE02 frame length does not match dimensions"));
    }
    credits.check(key, extent).map_err(invalid)?;
    let mut rgba = Vec::new();
    rgba.try_reserve_exact(pixels).map_err(io::Error::other)?;
    rgba.resize(pixels, 0);
    input.read_exact(&mut rgba)?;
    // Failed or partial records never reserve a slot or advance its sequence.
    credits.record(key, extent);
    Ok(Frame { key, extent, rgba })
}

#[derive(Clone, Copy)]
struct InFlight {
    tag: FrameTag,
    bytes: usize,
}

/// One credit per slot under a common RGBA limit. Keep the reservation until
/// the consumer has used or discarded the matching frame. A stale ACK cannot
/// release a replacement, and an ACK from a different session does nothing.
pub struct FrameCredits {
    session: SessionId,
    max_bytes: NonZeroUsize,
    pending: [Option<InFlight>; 2],
    last_sequence: [Option<FrameSequence>; 2],
}

impl FrameCredits {
    pub fn new(session: SessionId, max_bytes: NonZeroUsize) -> Self {
        Self {
            session,
            max_bytes,
            pending: [None; 2],
            last_sequence: [None; 2],
        }
    }

    pub fn in_flight_bytes(&self) -> usize {
        self.pending.iter().flatten().map(|frame| frame.bytes).sum()
    }

    /// Check before requesting readback when the adapter knows the extent.
    /// No state change. The codec also checks before accepting/writing bytes.
    pub fn check(&self, key: FrameKey, extent: Extent) -> io::Result<()> {
        let slot = key.tag.surface.view.slot.index();
        if key.session != self.session
            || self.last_sequence[slot].is_some_and(|seq| seq >= key.tag.sequence)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "stale AE02 frame key",
            ));
        }
        if self.pending[slot].is_some()
            || self
                .in_flight_bytes()
                .checked_add(extent.rgba_bytes())
                .is_none_or(|total| total > self.max_bytes.get())
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "AE02 frame credit unavailable",
            ));
        }
        Ok(())
    }

    /// For an adapter managing its own transport; the codec already reserves
    /// accepted frames, so do not call this in addition to writing or reading.
    pub fn reserve(&mut self, key: FrameKey, extent: Extent) -> io::Result<()> {
        self.check(key, extent)?;
        self.record(key, extent);
        Ok(())
    }

    pub fn acknowledge(&mut self, packet: &Message<Command>) -> bool {
        let Command::FrameAck(tag) = packet.body else {
            return false;
        };
        let slot = &mut self.pending[tag.surface.view.slot.index()];
        if packet.session != self.session || slot.is_none_or(|pending| pending.tag != tag) {
            return false;
        }
        *slot = None;
        true
    }

    fn record(&mut self, key: FrameKey, extent: Extent) {
        let slot = key.tag.surface.view.slot.index();
        self.pending[slot] = Some(InFlight {
            tag: key.tag,
            bytes: extent.rgba_bytes(),
        });
        self.last_sequence[slot] = Some(key.tag.sequence);
    }
}

/// Refuse input until the exact latest focus request is confirmed. An adapter
/// must additionally verify the current surface size generation and hit test.
pub struct FocusGate {
    session: SessionId,
    newest: Option<FocusGeneration>,
    pending: Option<Focus>,
    confirmed: Option<Focus>,
}

impl FocusGate {
    pub fn new(session: SessionId) -> Self {
        Self {
            session,
            newest: None,
            pending: None,
            confirmed: None,
        }
    }

    pub fn request(&mut self, request: Message<Focus>) -> bool {
        if request.session != self.session
            || self
                .newest
                .is_some_and(|generation| generation >= request.body.generation)
        {
            return false;
        }
        self.newest = Some(request.body.generation);
        self.pending = Some(request.body);
        self.confirmed = None;
        true
    }

    pub fn reply(&mut self, reply: &Message<Event>) -> bool {
        let Some(pending) = self.pending.filter(|_| reply.session == self.session) else {
            return false;
        };
        match reply.body {
            Event::FocusConfirmed(confirmed) if confirmed == pending => {
                self.confirmed = Some(confirmed)
            }
            Event::FocusRejected(generation) if generation == pending.generation => {
                self.confirmed = None
            }
            _ => return false,
        }
        self.pending = None;
        true
    }

    pub fn permits(&self, session: SessionId, input: &RoutedInput) -> bool {
        session == self.session
            && self.confirmed.is_some_and(|focus| {
                focus.generation == input.focus && focus.target == Some(input.surface.view)
            })
    }
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

fn write_header(out: &mut impl Write, tag: u8, len: usize, session: SessionId) -> io::Result<()> {
    let len = u32::try_from(len).map_err(io::Error::other)?;
    let mut header = [0; HEADER_BYTES];
    header[0] = tag;
    header[1..5].copy_from_slice(&len.to_le_bytes());
    header[5..].copy_from_slice(&session.get().to_le_bytes());
    out.write_all(&header)
}

fn read_header(input: &mut impl Read, session: SessionId) -> io::Result<Option<(u8, usize)>> {
    let mut header = [0; HEADER_BYTES];
    loop {
        match input.read(&mut header[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    input.read_exact(&mut header[1..])?;
    if header[5..] != session.get().to_le_bytes() {
        return Err(invalid("wrong AE02 session"));
    }
    let len = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
    Ok(Some((header[0], len)))
}

fn read_body<'a>(input: &mut impl Read, storage: &'a mut [u8], len: usize) -> io::Result<Body<'a>> {
    let body = storage
        .get_mut(..len)
        .ok_or_else(|| invalid("AE02 record exceeds its body limit"))?;
    input.read_exact(body)?;
    Ok(Body(body))
}

fn push_id(body: &mut Vec<u8>, id: u64) {
    body.extend_from_slice(&id.to_le_bytes());
}

fn push_view(body: &mut Vec<u8>, view: View) {
    body.push(view.slot.wire());
    push_id(body, view.generation.get());
}

fn push_surface(body: &mut Vec<u8>, surface: Surface) {
    push_view(body, surface.view);
    push_id(body, surface.size.get());
}

fn frame_tag_bytes(tag: FrameTag) -> [u8; FRAME_TAG_BYTES] {
    let mut bytes = [0; FRAME_TAG_BYTES];
    bytes[0] = tag.surface.view.slot.wire();
    bytes[1..VIEW_BYTES].copy_from_slice(&tag.surface.view.generation.get().to_le_bytes());
    bytes[VIEW_BYTES..SURFACE_BYTES].copy_from_slice(&tag.surface.size.get().to_le_bytes());
    bytes[SURFACE_BYTES..].copy_from_slice(&tag.sequence.get().to_le_bytes());
    bytes
}

fn push_extent(body: &mut Vec<u8>, extent: Extent) {
    body.extend_from_slice(&extent.width.to_le_bytes());
    body.extend_from_slice(&extent.height.to_le_bytes());
}

fn push_focus(body: &mut Vec<u8>, focus: Focus) {
    push_id(body, focus.generation.get());
    if let Some(view) = focus.target {
        push_view(body, view);
    } else {
        body.extend_from_slice(&[0; VIEW_BYTES]);
    }
}

struct Body<'a>(&'a [u8]);

impl Body<'_> {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let (head, tail) = self
            .0
            .split_at_checked(N)
            .ok_or_else(|| invalid("incomplete AE02 body"))?;
        self.0 = tail;
        Ok(head.try_into().unwrap())
    }

    fn number(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take()?))
    }

    fn request(&mut self) -> io::Result<RequestId> {
        RequestId::new(self.number()?).ok_or_else(|| invalid("zero AE02 request"))
    }

    fn boolean(&mut self) -> io::Result<bool> {
        match self.take::<1>()?[0] {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("invalid AE02 boolean")),
        }
    }

    fn view(&mut self) -> io::Result<View> {
        let slot = Slot::from_wire(self.take::<1>()?[0])?;
        self.binding(slot)
    }

    fn binding(&mut self, slot: Slot) -> io::Result<View> {
        let generation = BindingGeneration::new(self.number()?)
            .ok_or_else(|| invalid("zero AE02 binding generation"))?;
        Ok(View { slot, generation })
    }

    fn surface(&mut self) -> io::Result<Surface> {
        Ok(Surface {
            view: self.view()?,
            size: SizeGeneration::new(self.number()?)
                .ok_or_else(|| invalid("zero AE02 size generation"))?,
        })
    }

    fn frame_tag(&mut self) -> io::Result<FrameTag> {
        Ok(FrameTag {
            surface: self.surface()?,
            sequence: FrameSequence::new(self.number()?)
                .ok_or_else(|| invalid("zero AE02 frame sequence"))?,
        })
    }

    fn extent(&mut self) -> io::Result<Extent> {
        Extent::new(
            u32::from_le_bytes(self.take()?),
            u32::from_le_bytes(self.take()?),
        )
        .ok_or_else(|| invalid("invalid AE02 extent"))
    }

    fn focus_generation(&mut self) -> io::Result<FocusGeneration> {
        FocusGeneration::new(self.number()?).ok_or_else(|| invalid("zero AE02 focus generation"))
    }

    fn focus(&mut self) -> io::Result<Focus> {
        let generation = self.focus_generation()?;
        let target = match self.take::<1>()?[0] {
            0 if self.number()? == 0 => None,
            0 => return Err(invalid("nonzero binding for absent AE02 focus")),
            slot => Some(self.binding(Slot::from_wire(slot)?)?),
        };
        Ok(Focus { generation, target })
    }

    fn finish(self) -> io::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invalid("trailing bytes in AE02 body"))
        }
    }
}
