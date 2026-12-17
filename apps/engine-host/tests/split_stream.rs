//! Integration with the actual aether-engine-host binary. All rendered pages
//! are its own built-in loopback documents. No desktop or GPU adapter is used.
use render_bridge::{self as legacy, Packet};
use std::io::BufReader;
use std::io::Read;
#[cfg(feature = "split-v2")]
use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const FIXED: (u32, u32) = (320, 180);
const TEST_DEADLINE: Duration = Duration::from_secs(30);
const EXIT_DEADLINE: Duration = Duration::from_secs(5);

struct OwnedHost(Child);

impl OwnedHost {
    fn start(args: &[&str]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aether-engine-host"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        Self(
            command
                .args(args)
                .env("AETHER_GPU", "0")
                .env("AETHER_THEME", "light")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("start the test's own host"),
        )
    }

    fn bounded_wait(&mut self, deadline: Instant) -> ExitStatus {
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "owned host did not exit");
            thread::sleep(Duration::from_millis(10));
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

fn run_host(
    args: &[&str],
    drive: impl FnOnce(ChildStdin, BufReader<ChildStdout>) + Send + 'static,
) {
    let mut host = OwnedHost::start(args);
    let stdin = host.0.stdin.take().unwrap();
    let stdout = BufReader::new(host.0.stdout.take().unwrap());
    let (done, done_rx) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || {
        drive(stdin, stdout);
        let _ = done.try_send(());
    });
    let outcome = done_rx.recv_timeout(TEST_DEADLINE);
    if outcome.is_err() {
        // Only this test's child can hold the pipe open. Reap it before
        // joining the protocol driver, including after a panic.
        drop(host);
        worker.join().expect("owned protocol driver failed");
        panic!("owned protocol driver timed out: {outcome:?}");
    }
    worker.join().expect("owned protocol driver failed");
    assert!(host.bounded_wait(Instant::now() + EXIT_DEADLINE).success());
}

#[test]
fn the_actual_default_stream_still_uses_ae01() {
    for optional_history in [false, true] {
        let mut args = vec!["--stream"];
        if optional_history {
            args.push("--history-availability");
        }
        run_host(&args, move |stdin, mut stdout| {
            legacy::handshake(&mut stdout).expect("unchanged AE01 prefix");
            let mut local = false;
            let mut history = false;
            let mut frame = false;
            while !(local && frame && (!optional_history || history)) {
                match legacy::read_packet(&mut stdout).unwrap() {
                    Packet::Frame {
                        width,
                        height,
                        rgba,
                    } => {
                        assert_eq!((width, height), FIXED);
                        assert_eq!(rgba.len(), (FIXED.0 * FIXED.1 * 4) as usize);
                        frame = true;
                    }
                    Packet::Event(text) => {
                        assert!(!text.starts_with("AETHER_ERROR="), "legacy page error");
                        assert_ne!(text, render_bridge::control::PAGE_SCROLL_KEYS_EVENT);
                        if let Some(address) = text.strip_prefix("AETHER_URL=") {
                            assert!(is_start(address));
                            local = true;
                        }
                        if text.starts_with("AETHER_HISTORY=") {
                            assert!(optional_history, "default mode sent optional history");
                            history = true;
                        }
                    }
                }
            }
            drop(stdin);
            std::io::copy(&mut stdout, &mut std::io::sink()).unwrap();
        });
    }
}

#[test]
fn actual_ae01_page_keys_move_the_same_local_document_down_and_up() {
    use render_bridge::control::{Control, PAGE_SCROLL_KEYS_ARG, PAGE_SCROLL_KEYS_EVENT};
    use std::io::Write as _;

    // Servo's default page step subtracts two lines from the viewport.
    // 176 px keeps the built-in page scrollable and its badge in frame.
    const HEIGHT: usize = 176;
    const STRIDE: usize = 320 * 4;
    fn badge_row(rgba: &[u8]) -> Option<usize> {
        // AE01 swaps red and blue. Detect the flat, unique About badge
        // fill in either channel order, not font shapes or frame counters.
        const TINT: [[u8; 4]; 2] = [[232, 225, 250, 255], [250, 225, 232, 255]];
        rgba.as_chunks::<STRIDE>().0.iter().position(|row| {
            row[36 * 4..126 * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|pixel| TINT.contains(pixel))
                .count()
                >= 16
        })
    }

    run_host(
        &["--stream", "--history-availability", PAGE_SCROLL_KEYS_ARG],
        |mut input, mut output| {
            legacy::handshake(&mut output).unwrap();
            let mut start = None;
            let mut advertised = false;
            while start.is_none() || !advertised {
                if let Packet::Event(text) = legacy::read_packet(&mut output).unwrap() {
                    if text == PAGE_SCROLL_KEYS_EVENT {
                        assert!(!advertised, "page keys were advertised twice");
                        advertised = true;
                    } else if let Some(address) = text.strip_prefix("AETHER_URL=") {
                        assert!(is_start(address));
                        start = Some(address.to_owned());
                    }
                }
            }
            let about = format!("{}about", start.unwrap());
            let mut send = |command: Control| {
                input.write_all(&command.encode().unwrap()).unwrap();
                input.flush().unwrap();
            };
            send(Control::Resize(320, HEIGHT as u32, 1.));
            send(Control::Navigate(about.clone()));
            let mut committed = false;
            let mut badge_at = |wanted: &dyn Fn(usize) -> bool| loop {
                match legacy::read_packet(&mut output).unwrap() {
                    Packet::Event(text) if text == PAGE_SCROLL_KEYS_EVENT => {
                        panic!("page keys were advertised twice")
                    }
                    Packet::Event(text) => {
                        if let Some(address) = text.strip_prefix("AETHER_URL=") {
                            if committed {
                                assert_eq!(address, about, "page scroll navigated");
                            }
                            committed |= address == about;
                        }
                        assert!(!text.starts_with("AETHER_ERROR="), "local page failed");
                    }
                    Packet::Frame {
                        width: 320,
                        height,
                        rgba,
                    } if height == HEIGHT as u32 && committed => {
                        if let Some(row) = badge_row(&rgba)
                            && wanted(row)
                        {
                            break row;
                        }
                    }
                    Packet::Frame { .. } => {}
                }
            };
            let initial_row = badge_at(&|row| row > 24);
            send(Control::Focus(true));
            send(Control::PageDown);
            let down_row = badge_at(&|row| row + 12 <= initial_row);
            send(Control::PageUp);
            assert!(badge_at(&|row| row == initial_row) > down_row);
            drop(input);
            std::io::copy(&mut output, &mut std::io::sink()).unwrap();
        },
    );
}

fn is_start(address: &str) -> bool {
    address
        .strip_prefix("http://127.0.0.1:")
        .and_then(|tail| tail.strip_suffix('/'))
        .and_then(|port| port.parse::<u16>().ok())
        .is_some_and(|port| port != 0)
}

#[cfg(not(feature = "split-v2"))]
#[test]
fn a_default_build_does_not_silently_run_ae01_for_an_ae02_request() {
    let mut child = OwnedHost::start(&["--stream", "--split-v2"]);
    drop(child.0.stdin.take());
    let status = child.bounded_wait(Instant::now() + TEST_DEADLINE);
    let mut bytes = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .take(32)
        .read_to_end(&mut bytes)
        .unwrap();
    assert!(!status.success());
    assert!(
        bytes.is_empty(),
        "disabled split mode wrote a protocol prefix"
    );
}

#[cfg(feature = "split-v2")]
mod split {
    use super::*;
    use render_bridge::control::Control;
    use render_bridge::split::{
        self, BindingGeneration, Change, Command, Event, Extent, Focus, FocusGeneration, Frame,
        FrameCredits, HostPacket, Message, PageField, RequestId, RoutedInput, SessionId,
        SizeGeneration, Slot, Surface, View, Viewport, WebInput,
    };
    use std::num::NonZeroUsize;

    struct Pipe {
        input: ChildStdin,
        output: BufReader<ChildStdout>,
        session: SessionId,
        credits: FrameCredits,
    }

    impl Pipe {
        fn open(mut input: ChildStdin, mut output: BufReader<ChildStdout>) -> Self {
            let session = SessionId::new(1).unwrap();
            split::write_hello(&mut input, session).unwrap();
            input.flush().unwrap();
            assert_eq!(split::read_hello(&mut output).unwrap(), session);
            let per_slot = Extent::new(FIXED.0, FIXED.1).unwrap().rgba_bytes();
            Self {
                input,
                output,
                session,
                credits: FrameCredits::new(session, NonZeroUsize::new(2 * per_slot).unwrap()),
            }
        }

        fn send(&mut self, body: Command) {
            let packet = Message {
                session: self.session,
                body,
            };
            if matches!(packet.body, Command::FrameAck(_)) {
                assert!(
                    self.credits.acknowledge(&packet),
                    "ack for a frame not received"
                );
            }
            split::write_command(&mut self.input, &packet).unwrap();
            self.input.flush().unwrap();
        }

        fn next(&mut self) -> HostPacket {
            split::read_host_packet(&mut self.output, &mut self.credits)
                .expect("valid AE02 record within slot credits")
                .expect("host did not exit during the test")
        }

        fn ack(&mut self, frame: Frame) {
            let tag = frame.key().tag;
            drop(frame);
            self.send(Command::FrameAck(tag));
        }

        fn until_event(&mut self, wanted: Event) {
            loop {
                match self.next() {
                    HostPacket::Event(event) if event.body == wanted => return,
                    HostPacket::Frame(frame) => self.ack(frame),
                    _ => {}
                }
            }
        }

        fn expect_event_with_credits_held(&mut self, wanted: Event) {
            loop {
                match self.next() {
                    HostPacket::Event(event) if event.body == wanted => return,
                    HostPacket::Event(_) => {}
                    HostPacket::Frame(_) => panic!("a slot sent another frame before its ACK"),
                }
            }
        }

        fn close(self) {
            let Self {
                input, mut output, ..
            } = self;
            drop(input);
            std::io::copy(&mut output, &mut std::io::sink()).unwrap();
        }
    }

    fn surface(slot: Slot) -> Surface {
        Surface {
            view: View {
                slot,
                generation: BindingGeneration::new(1).unwrap(),
            },
            size: SizeGeneration::new(1).unwrap(),
        }
    }

    fn pointer(
        pipe: &mut Pipe,
        target: Surface,
        focus: FocusGeneration,
        tag: u8,
        x: f32,
        y: f32,
        delta: f32,
    ) {
        pipe.send(Command::Input(RoutedInput {
            surface: target,
            focus,
            input: WebInput::new(Control::Pointer(tag, x, y, delta)).unwrap(),
        }));
    }

    fn link(frame: &Frame) -> Option<(f32, f32)> {
        let (width, height) = (
            frame.extent().width() as usize,
            frame.extent().height() as usize,
        );
        // Same light accent underline as the existing host resize hit test.
        // Look only inside the lower-left half of the 320×180 built-in card,
        // not at its brand icon. There is only one accent link on this page.
        let stride = 4 * width;
        let accent = [[105, 74, 176, 255], [176, 74, 105, 255]];
        for y in height / 2..height.saturating_sub(12) {
            let row = &frame.rgba()[y * stride..(y + 1) * stride];
            let mut count = 0;
            for x in 40..width / 2 {
                if accent.iter().any(|color| row[x * 4..x * 4 + 4] == *color) {
                    count += 1;
                    if count >= 40 {
                        return Some(((x - count / 2) as f32, (y - 5) as f32));
                    }
                } else {
                    count = 0;
                }
            }
        }
        None
    }

    fn painted(frame: &Frame) -> bool {
        matches!(
            frame.rgba().get(..4),
            Some([243, 243, 247, 255] | [247, 243, 243, 255])
        )
    }

    fn about_badge(frame: &Frame) -> bool {
        let stride = frame.extent().width() as usize * 4;
        let tint = [[232, 225, 250, 255], [250, 225, 232, 255]];
        // About has a lavender badge near the top-left, unlike the start
        // page. Look at pixels, not merely the frame's header or its title.
        let mut count = 0;
        for row in frame.rgba().chunks_exact(stride).skip(28).take(52) {
            for pixel in row[36 * 4..106 * 4].as_chunks::<4>().0 {
                count += usize::from(tint.contains(pixel));
            }
        }
        count >= 24
    }

    #[test]
    fn incomplete_hello_is_rejected_without_a_reply() {
        let mut host = OwnedHost::start(&["--stream", "--split-v2"]);
        let mut input = host.0.stdin.take().unwrap();
        input.write_all(b"AE02\n").unwrap();
        input.flush().unwrap();
        // Keep this pipe open: the bounded handshake, not EOF, must finish
        // the process before it starts a rendering context.
        let status = host.bounded_wait(Instant::now() + TEST_DEADLINE);
        drop(input);
        assert_eq!(status.code(), Some(1));
        let mut bytes = Vec::new();
        host.0
            .stdout
            .take()
            .unwrap()
            .take(32)
            .read_to_end(&mut bytes)
            .unwrap();
        assert!(bytes.is_empty(), "a partial handshake received a reply");
    }

    #[test]
    fn actual_split_host_resizes_only_selected_surface_after_its_ack() {
        const RESIZED: (u32, u32) = (640, 90);
        run_host(&["--stream", "--split-v2"], |input, output| {
            let mut pipe = Pipe::open(input, output);
            let a = surface(Slot::A);
            let b = surface(Slot::B);
            let request = |n| RequestId::new(n).unwrap();
            pipe.send(Command::Change(request(1), Change::Open(a.view)));
            loop {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body
                            && page.view == a.view
                            && page.field == PageField::Url
                            && is_start(page.text())
                        {
                            break;
                        }
                    }
                    HostPacket::Frame(frame) => pipe.ack(frame),
                }
            }
            pipe.send(Command::Change(request(2), Change::Open(b.view)));
            pipe.until_event(Event::Applied(request(2)));
            pipe.send(Command::Change(request(3), Change::SetSplit(true)));
            let mut old = [None, None];
            let mut split = false;
            while !split || old.iter().any(Option::is_none) {
                match pipe.next() {
                    HostPacket::Event(event) => split |= event.body == Event::Applied(request(3)),
                    HostPacket::Frame(frame) => {
                        let route = frame.key().tag.surface;
                        let i = usize::from(route.view.slot == Slot::B);
                        assert_eq!(route, [a, b][i]);
                        assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                        if painted(&frame) {
                            assert!(old[i].replace(frame).is_none());
                        } else {
                            pipe.ack(frame);
                        }
                    }
                }
            }

            let resized = Viewport::new(Extent::new(RESIZED.0, RESIZED.1).unwrap(), 1.).unwrap();
            pipe.send(Command::Change(request(4), Change::Resize(a, resized)));
            // Applied alone is not a frame, and the old slot lease still owns A.
            pipe.expect_event_with_credits_held(Event::Applied(request(4)));
            let previous = old[0].take().unwrap();
            let previous_seq = previous.key().tag.sequence;
            pipe.ack(previous);
            let actual_a = next_frame(&mut pipe);
            assert_eq!(actual_a.key().tag.surface.view, a.view);
            assert_eq!(
                actual_a.key().tag.surface.size,
                SizeGeneration::new(2).unwrap()
            );
            assert!(actual_a.key().tag.sequence > previous_seq);
            assert_eq!(
                (actual_a.extent().width(), actual_a.extent().height()),
                RESIZED
            );
            assert!(
                reflowed_card(&actual_a),
                "first new A frame still used old CSS layout"
            );

            // A stale generation cannot change the extent. B still has its original lease.
            pipe.send(Command::Change(request(5), Change::Resize(a, resized)));
            pipe.expect_event_with_credits_held(Event::Rejected(request(5)));
            pipe.send(Command::Change(request(6), Change::SetSplit(false)));
            pipe.expect_event_with_credits_held(Event::Applied(request(6)));
            pipe.send(Command::Change(request(7), Change::SetSplit(true)));
            pipe.expect_event_with_credits_held(Event::Applied(request(7)));
            pipe.ack(old[1].take().unwrap());
            let actual_b = next_frame(&mut pipe);
            assert_eq!(actual_b.key().tag.surface, b);
            assert_eq!(
                (actual_b.extent().width(), actual_b.extent().height()),
                FIXED
            );
            let b_seq = actual_b.key().tag.sequence;

            // Reopening uses its new binding and can inherit A's backing extent.
            // The previous B lease is kept until its exact ACK, not just Close/Open.
            pipe.send(Command::Change(request(8), Change::Close(b.view)));
            pipe.expect_event_with_credits_held(Event::Applied(request(8)));
            let replacement = View {
                slot: Slot::B,
                generation: BindingGeneration::new(2).unwrap(),
            };
            pipe.send(Command::Change(request(9), Change::Open(replacement)));
            pipe.expect_event_with_credits_held(Event::Applied(request(9)));
            pipe.send(Command::Change(request(10), Change::SetSplit(true)));
            pipe.expect_event_with_credits_held(Event::Applied(request(10)));
            pipe.ack(actual_b);
            let reopened = next_frame(&mut pipe);
            assert_eq!(reopened.key().tag.surface.view, replacement);
            assert_eq!(
                reopened.key().tag.surface.size,
                SizeGeneration::new(1).unwrap()
            );
            assert!(reopened.key().tag.sequence > b_seq);
            assert_eq!(
                (reopened.extent().width(), reopened.extent().height()),
                RESIZED
            );
            pipe.ack(reopened);
            pipe.ack(actual_a);
            pipe.close();
        });
    }

    fn next_frame(pipe: &mut Pipe) -> Frame {
        loop {
            if let HostPacket::Frame(frame) = pipe.next() {
                return frame;
            }
        }
    }

    fn reflowed_card(frame: &Frame) -> bool {
        painted(frame) && reflowed_card_rows(frame.rgba(), frame.extent())
    }

    fn reflowed_card_rows(rgba: &[u8], extent: Extent) -> bool {
        let w = extent.width() as usize;
        let h = extent.height() as usize;
        let canvas = &rgba[..4];
        let white = [255; 4];
        // At 640x90 the centered 560px card starts at x=40, not the
        // old 16px margin doubled to 32. Sample straight side edges.
        (h * 2 / 3..h - 3).step_by(4).any(|y| {
            let pixel = |x: usize| &rgba[(y * w + x) * 4..][..4];
            pixel(35) == canvas
                && pixel(w - 36) == canvas
                && pixel(46) == white
                && pixel(w - 47) == white
        })
    }

    #[test]
    fn resize_cpu_pixel_boundary_rejects_stretched_layout() {
        let extent = Extent::new(640, 90).unwrap();
        let card = |margin: usize| {
            let w = extent.width() as usize;
            let h = extent.height() as usize;
            let canvas = [243, 243, 247, 255];
            let mut rgb = canvas.repeat(w * h);
            for row in rgb.chunks_exact_mut(w * 4).skip(55) {
                row[margin * 4..(w - margin) * 4].fill(255);
            }
            rgb
        };
        assert!(!reflowed_card_rows(&card(32), extent));
        assert!(reflowed_card_rows(&card(40), extent));
    }

    #[test]
    fn actual_split_host_keeps_two_credits_and_routes_a_local_click() {
        run_host(&["--stream", "--split-v2"], |input, output| {
            let mut pipe = Pipe::open(input, output);
            let a = surface(Slot::A);
            let b = surface(Slot::B);
            let request = |n| RequestId::new(n).unwrap();
            pipe.send(Command::Change(request(1), Change::Open(a.view)));

            // The engine API requires a live local origin before staging B.
            let initial = loop {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body
                            && page.view == a.view
                            && page.field == PageField::Url
                            && is_start(page.text())
                        {
                            break page.text().to_owned();
                        }
                    }
                    HostPacket::Frame(frame) => pipe.ack(frame),
                }
            };
            pipe.send(Command::Change(request(2), Change::Open(b.view)));
            pipe.until_event(Event::Applied(request(2)));
            pipe.send(Command::Change(request(3), Change::SetSplit(true)));
            let mut slots = [None, None];
            let mut split = false;
            let mut b_at_start = false;
            while !split || !b_at_start || slots.iter().any(Option::is_none) {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        split |= event.body == Event::Applied(request(3));
                        if let Event::Page(page) = event.body
                            && page.view == b.view
                            && page.field == PageField::Url
                        {
                            assert_eq!(page.text(), initial);
                            b_at_start = true;
                        }
                    }
                    HostPacket::Frame(frame) => {
                        assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                        let route = frame.key().tag.surface;
                        let index = usize::from(route.view.slot == Slot::B);
                        assert_eq!(route, [a, b][index]);
                        if painted(&frame) {
                            assert!(slots[index].replace(frame).is_none());
                        } else {
                            pipe.ack(frame);
                        }
                    }
                }
            }

            // Both slots still owe an ACK: commands, replies and focus progress
            // independently without a second RGBA payload for either slot.
            let old_size = Viewport::new(Extent::new(640, 360).unwrap(), 1.).unwrap();
            pipe.send(Command::Change(request(4), Change::Resize(a, old_size)));
            pipe.expect_event_with_credits_held(Event::Rejected(request(4)));
            let generation = FocusGeneration::new(1).unwrap();
            let focus = Focus {
                generation,
                target: Some(a.view),
            };
            pipe.send(Command::SetFocus(focus));
            pipe.expect_event_with_credits_held(Event::FocusConfirmed(focus));

            let first_a = slots[0].take().unwrap();
            let mut point = link(&first_a);
            pipe.ack(first_a);
            if point.is_none() {
                // Scroll the actual built-in document to reveal its link at
                // the fixed size. This is input, never a layout sleep/fence.
                pointer(&mut pipe, a, generation, b'W', 75., 125., -420.);
            }
            while point.is_none() {
                if let HostPacket::Frame(frame) = pipe.next() {
                    assert_eq!(frame.key().tag.surface, a);
                    point = link(&frame);
                    pipe.ack(frame);
                }
            }
            let (x, y) = point.unwrap();
            pointer(&mut pipe, a, generation, b'M', x, y, 0.);
            pointer(&mut pipe, a, generation, b'D', x, y, 0.);
            pointer(&mut pipe, a, generation, b'U', x, y, 0.);
            let about = format!("{initial}about");
            let mut arrived = false;
            let mut titled = false;
            let mut about_frame = None;
            while !(arrived && titled && about_frame.is_some()) {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body {
                            if page.field == PageField::Url && page.view == b.view {
                                assert_eq!(page.text(), initial);
                            }
                            if page.view == a.view {
                                arrived |= page.field == PageField::Url && page.text() == about;
                                titled |= page.field == PageField::Title
                                    && page.text() == "О проекте — Aether";
                            }
                        }
                    }
                    HostPacket::Frame(frame) => {
                        assert_eq!(frame.key().tag.surface, a, "B still awaits ACK");
                        if painted(&frame) && about_badge(&frame) {
                            about_frame = Some(frame);
                        } else {
                            pipe.ack(frame);
                        }
                    }
                }
            }

            let defocus = Focus {
                generation: FocusGeneration::new(2).unwrap(),
                target: None,
            };
            pipe.send(Command::SetFocus(defocus));
            pipe.expect_event_with_credits_held(Event::FocusConfirmed(defocus));
            pipe.send(Command::SetFocus(focus));
            pipe.expect_event_with_credits_held(Event::FocusRejected(focus.generation));
            let next_focus = Focus {
                generation: FocusGeneration::new(3).unwrap(),
                target: Some(b.view),
            };
            pipe.send(Command::SetFocus(next_focus));
            pipe.expect_event_with_credits_held(Event::FocusConfirmed(next_focus));
            pipe.ack(slots[1].take().unwrap());
            loop {
                match pipe.next() {
                    HostPacket::Frame(frame) => {
                        assert_eq!(frame.key().tag.surface, b, "A still awaits ACK");
                        assert!(
                            painted(&frame) && !about_badge(&frame),
                            "B did not keep its start page"
                        );
                        pipe.ack(frame);
                        break;
                    }
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body
                            && page.view == b.view
                            && page.field == PageField::Url
                        {
                            assert_eq!(page.text(), initial);
                        }
                    }
                }
            }
            pipe.ack(about_frame.unwrap());
            pipe.close();
        });
    }

    mod peer_recovery;
    mod peer_reshow;
    mod peer_resize;
}

#[cfg(feature = "split-v2")]
#[path = "../src/reveal_readback.rs"]
mod reveal_readback;
