//! Integration with the actual aether-engine-host binary. All rendered pages
//! are its own built-in loopback documents. No desktop or GPU adapter is used.
use render_bridge::{self as legacy, Packet};
use std::io::BufReader;
use std::io::Read;
#[cfg(feature = "split-v2")]
use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, mpsc};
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
    run_host_with_deadline_context(args, drive, || {});
}

fn run_host_with_deadline_context(
    args: &[&str],
    drive: impl FnOnce(ChildStdin, BufReader<ChildStdout>) + Send + 'static,
    on_deadline: impl FnOnce(),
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
    if matches!(outcome, Err(mpsc::RecvTimeoutError::Timeout)) {
        on_deadline();
    }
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

#[derive(Clone, Copy, Debug)]
enum PageKeyStage {
    FirstFrame,
    Down,
    Up,
    BeforeResize,
}

#[derive(Debug, Default)]
struct PageKeyFrames {
    seen: usize,
    last_frame: Option<(usize, u32, u32)>,
    eligible: usize,
    with_badge: usize,
    last_eligible_badge_row: Option<usize>,
    badge_row_range: Option<(usize, usize)>,
    accepted_row: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default)]
struct PageKeyStartup {
    root_seen: bool,
    advertised: bool,
    initial_history: bool,
    complete: bool,
}

impl PageKeyStartup {
    fn ready(self) -> bool {
        self.root_seen && self.advertised && self.initial_history && self.complete
    }
}

fn page_keys_start_address(
    output: &mut impl Read,
    mut observe: impl FnMut(PageKeyStartup),
) -> String {
    use render_bridge::control::PAGE_SCROLL_KEYS_EVENT;

    let mut start = None;
    let mut signals = PageKeyStartup::default();
    while !signals.ready() {
        let packet = legacy::read_packet(output).expect("AE01 startup before local navigation");
        if let Packet::Event(text) = packet {
            match text.as_str() {
                PAGE_SCROLL_KEYS_EVENT => {
                    assert!(!signals.advertised, "page keys were advertised twice");
                    signals.advertised = true;
                }
                "AETHER_HISTORY=00" => signals.initial_history = true,
                "AETHER_LOAD=Complete" => signals.complete = true,
                _ => {
                    if let Some(address) = text.strip_prefix("AETHER_URL=") {
                        assert!(is_start(address));
                        start = Some(address.to_owned());
                        signals.root_seen = true;
                    }
                    assert!(!text.starts_with("AETHER_ERROR="), "local startup failed");
                }
            }
            observe(signals);
        }
    }
    start.expect("ready startup has a local root")
}

#[derive(Default)]
struct PageKeyProgress {
    stage: Option<PageKeyStage>,
    startup: PageKeyStartup,
    committed_about: bool,
    frames_read: usize,
    stages: [PageKeyFrames; 4],
    before_resize: Option<PageKeyPreResize>,
    summary_reported: bool,
}

impl PageKeyProgress {
    fn record(
        &mut self,
        stage: PageKeyStage,
        (width, height): (u32, u32),
        eligible_badge: Option<Option<usize>>,
        accepted_row: Option<usize>,
    ) {
        self.frames_read += 1;
        let frames = &mut self.stages[stage as usize];
        frames.seen += 1;
        frames.last_frame = Some((self.frames_read, width, height));
        if let Some(badge) = eligible_badge {
            frames.eligible += 1;
            frames.last_eligible_badge_row = badge;
            if let Some(row) = badge {
                frames.with_badge += 1;
                frames.badge_row_range = Some(
                    frames
                        .badge_row_range
                        .map_or((row, row), |(min, max)| (min.min(row), max.max(row))),
                );
            }
        }
        if accepted_row.is_some() {
            frames.accepted_row = accepted_row;
        }
    }

    fn take_summary(&mut self) -> Option<String> {
        (!std::mem::replace(&mut self.summary_reported, true)).then(|| self.summary())
    }

    fn summary(&self) -> String {
        let [first, down, up, _] = &self.stages;
        // AE01 does not carry a generation. Ordinal counts only stdout frames
        // read during these proof stages, not renderer/viewport epochs.
        format!(
            "AE01 page keys: stage={:?} committed_about={} frames_read={} startup={:?}; \
             last_frame=(ordinal,width,height), no wire generation; \
             FirstFrame={first:?}; Down={down:?}; Up={up:?}; BeforeResize={:?}",
            self.stage, self.committed_about, self.frames_read, self.startup, self.before_resize
        )
    }
}

fn report_page_key_progress(progress: &Mutex<PageKeyProgress>) {
    let report = progress
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take_summary();
    if let Some(report) = report {
        eprintln!("{report}");
    }
}

#[test]
fn page_key_read_failure_reports_only_once_before_or_after_local_commit() {
    for committed_about in [false, true] {
        let mut progress = PageKeyProgress {
            stage: Some(PageKeyStage::FirstFrame),
            committed_about,
            ..PageKeyProgress::default()
        };
        if committed_about {
            progress.record(PageKeyStage::FirstFrame, (320, 176), Some(None), None);
        }

        let report = progress.take_summary().expect("first failure report");
        let observed = usize::from(committed_about);
        assert!(report.contains(&format!(
            "stage=Some(FirstFrame) committed_about={committed_about} frames_read={observed}"
        )));
        assert!(report.contains(&format!("eligible: {observed}, with_badge: 0")));
        assert!(
            progress.take_summary().is_none(),
            "watchdog cannot report twice"
        );
    }
}

#[test]
fn page_key_deadline_context_distinguishes_ineligible_and_missing_badge_frames() {
    use PageKeyStage::{Down, FirstFrame, Up};
    let mut progress = PageKeyProgress {
        stage: Some(Down),
        committed_about: true,
        ..PageKeyProgress::default()
    };
    progress.record(FirstFrame, (320, 180), None, None);
    progress.record(FirstFrame, (320, 176), Some(Some(41)), Some(41));
    progress.record(Down, (320, 176), Some(Some(34)), None);
    progress.record(Down, (320, 176), Some(None), None);
    progress.record(Down, (320, 176), Some(Some(37)), None);
    progress.record(Down, (320, 176), Some(None), None);
    let first = &progress.stages[FirstFrame as usize];
    assert_eq!((first.seen, first.eligible, first.with_badge), (2, 1, 1));
    assert_eq!(first.accepted_row, Some(41));
    let down = &progress.stages[Down as usize];
    assert_eq!(down.last_frame, Some((6, 320, 176)));
    assert_eq!((down.seen, down.eligible, down.with_badge), (4, 4, 2));
    assert_eq!(down.badge_row_range, Some((34, 37)));
    assert_eq!(down.last_eligible_badge_row, None);
    assert_eq!(down.accepted_row, None);
    assert_eq!(progress.stages[Up as usize].seen, 0);
    let message = progress.summary();
    assert!(message.contains("stage=Some(Down) committed_about=true frames_read=6"));
    assert!(message.contains("no wire generation"));
}

#[test]
fn page_key_navigation_waits_for_the_initial_load_and_history() {
    use render_bridge::control::PAGE_SCROLL_KEYS_EVENT;

    const ROOT: &str = "http://127.0.0.1:41234/";
    const ROOT_EVENT: &str = "AETHER_URL=http://127.0.0.1:41234/";
    const HISTORY_READY: &str = "AETHER_HISTORY=00";
    const LOAD_READY: &str = "AETHER_LOAD=Complete";
    const NEXT: &str = "AETHER_TITLE=next packet";
    for (first_signal, second_signal) in [(HISTORY_READY, LOAD_READY), (LOAD_READY, HISTORY_READY)]
    {
        let wire: Vec<_> = [
            ROOT_EVENT,
            PAGE_SCROLL_KEYS_EVENT,
            "AETHER_LOAD=HeadParsed",
            "AETHER_HISTORY=?",
            first_signal,
            second_signal,
            NEXT,
        ]
        .into_iter()
        .flat_map(|text| {
            legacy::event_header(text.len())
                .unwrap()
                .into_iter()
                .chain(text.bytes())
        })
        .collect();
        let mut packets = wire.as_slice();
        let mut observations = Vec::new();
        assert_eq!(
            page_keys_start_address(&mut packets, |signals| observations.push(signals)),
            ROOT
        );
        assert_eq!(observations.len(), 6);
        assert!(observations[..5].iter().all(|signals| !signals.ready()));
        assert!(observations[5].ready());
        assert!(matches!(
            legacy::read_packet(&mut packets).unwrap(),
            Packet::Event(text) if text == NEXT
        ));
    }
}

fn page_key_badge_row(rgba: &[u8]) -> Option<usize> {
    const STRIDE: usize = 320 * 4;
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

#[derive(Clone, Copy, Debug, Default)]
struct PageKeyPreResize {
    committed: bool,
    completed: bool,
    painted: bool,
}

impl PageKeyPreResize {
    fn observe(&mut self, packet: &Packet, about: &str) {
        use render_bridge::control::PAGE_SCROLL_KEYS_EVENT;

        match packet {
            Packet::Event(text) => {
                assert_ne!(
                    text, PAGE_SCROLL_KEYS_EVENT,
                    "page keys were advertised twice"
                );
                assert!(!text.starts_with("AETHER_ERROR="), "local page failed");
                if let Some(address) = text.strip_prefix("AETHER_URL=") {
                    if self.committed {
                        assert_eq!(address, about, "page navigated before the resize");
                    }
                    self.committed |= address == about;
                }
                self.completed |= self.committed && text == "AETHER_LOAD=Complete";
            }
            Packet::Frame {
                width,
                height,
                rgba,
            } => {
                self.painted |= self.committed
                    && (*width, *height) == FIXED
                    && page_key_badge_row(rgba).is_some_and(|row| row > 24);
            }
        }
    }

    fn ready(self) -> bool {
        self.committed && self.completed && self.painted
    }
}

fn wait_for_about_before_resize(
    output: &mut impl Read,
    about: &str,
    progress: &Mutex<PageKeyProgress>,
) {
    let mut observation = PageKeyPreResize::default();
    {
        let mut progress = progress.lock().unwrap();
        progress.stage = Some(PageKeyStage::BeforeResize);
        progress.before_resize = Some(observation);
    }
    while !observation.ready() {
        let packet = legacy::read_packet(output).unwrap_or_else(|error| {
            report_page_key_progress(progress);
            panic!("AE01 BeforeResize read failed: {:?}", error.kind());
        });
        observation.observe(&packet, about);
        let mut progress = progress.lock().unwrap();
        progress.committed_about = observation.committed;
        progress.before_resize = Some(observation);
    }
}

#[test]
fn stable_about_control_needs_both_loaded_origin_and_exact_pixels() {
    let about = "http://127.0.0.1:41234/about";
    let other = "http://127.0.0.1:41235/about";
    let completed = Packet::Event("AETHER_LOAD=Complete".into());
    let committed = Packet::Event(format!("AETHER_URL={about}"));
    let mut rgba = vec![0; (FIXED.0 * FIXED.1 * 4) as usize];
    let row = FIXED.0 as usize * 4 * 25;
    for x in 36..52 {
        rgba[row + x * 4..row + x * 4 + 4].copy_from_slice(&[232, 225, 250, 255]);
    }
    let painted = Packet::Frame {
        width: FIXED.0,
        height: FIXED.1,
        rgba,
    };
    for (first, last) in [(&painted, &completed), (&completed, &painted)] {
        let mut observation = PageKeyPreResize::default();
        for packet in [
            &Packet::Event(format!("AETHER_URL={other}")),
            &completed,
            &painted,
        ] {
            observation.observe(packet, about);
        }
        assert!(!observation.ready());
        observation.observe(&committed, about);
        observation.observe(first, about);
        assert!(!observation.ready());
        observation.observe(last, about);
        assert!(observation.ready());
    }
}

#[test]
fn actual_ae01_page_keys_move_the_same_local_document_down_and_up() {
    drive_actual_ae01_page_keys(false);
}

#[test]
#[ignore = "independent diagnostic control; run by exact test name"]
fn actual_ae01_page_keys_after_resizing_a_stable_about_document() {
    drive_actual_ae01_page_keys(true);
}

fn drive_actual_ae01_page_keys(wait_for_stable_about: bool) {
    use render_bridge::control::{Control, PAGE_SCROLL_KEYS_ARG, PAGE_SCROLL_KEYS_EVENT};
    use std::io::Write as _;

    // Servo's default page step subtracts two lines from the viewport.
    // 176 px keeps the built-in page scrollable and its badge in frame.
    const HEIGHT: usize = 176;
    let progress = Arc::new(Mutex::new(PageKeyProgress::default()));
    let driver_progress = Arc::clone(&progress);
    run_host_with_deadline_context(
        &[
            "--stream",
            "--history-availability",
            PAGE_SCROLL_KEYS_ARG,
            if wait_for_stable_about {
                "--observe-ae01-stable"
            } else {
                "--observe-ae01-overlap"
            },
        ],
        move |mut input, mut output| {
            legacy::handshake(&mut output).unwrap();
            // The host announces its address and capabilities before Servo's
            // initial browsing context exists. Match the history smoke: don't
            // queue Navigate until Servo has reported actual history and load.
            let start = page_keys_start_address(&mut output, |signals| {
                driver_progress.lock().unwrap().startup = signals;
            });
            let about = format!("{start}about");
            let mut send = |command: Control| {
                input.write_all(&command.encode().unwrap()).unwrap();
                input.flush().unwrap();
            };
            if !wait_for_stable_about {
                // Keep the original overlap check in the mandatory suite.
                send(Control::Resize(320, HEIGHT as u32, 1.));
            }
            send(Control::Navigate(about.clone()));
            if wait_for_stable_about {
                wait_for_about_before_resize(&mut output, &about, &driver_progress);
                send(Control::Resize(320, HEIGHT as u32, 1.));
            }
            let mut committed = wait_for_stable_about;
            let mut badge_at = |stage, wanted: &dyn Fn(usize) -> bool| {
                driver_progress.lock().unwrap().stage = Some(stage);
                loop {
                    let packet = legacy::read_packet(&mut output).unwrap_or_else(|error| {
                        // The host may exit before the outer watchdog fires.
                        report_page_key_progress(&driver_progress);
                        panic!("AE01 {stage:?} read failed: {:?}", error.kind());
                    });
                    match packet {
                        Packet::Event(text) if text == PAGE_SCROLL_KEYS_EVENT => {
                            panic!("page keys were advertised twice")
                        }
                        Packet::Event(text) => {
                            if let Some(address) = text.strip_prefix("AETHER_URL=") {
                                if committed {
                                    assert_eq!(address, about, "page scroll navigated");
                                }
                                committed |= address == about;
                                driver_progress.lock().unwrap().committed_about = committed;
                            }
                            assert!(!text.starts_with("AETHER_ERROR="), "local page failed");
                        }
                        Packet::Frame {
                            width,
                            height,
                            rgba,
                        } => {
                            let eligible_badge =
                                (width == 320 && height == HEIGHT as u32 && committed)
                                    .then(|| page_key_badge_row(&rgba));
                            let accepted = eligible_badge.flatten().filter(|&row| wanted(row));
                            driver_progress.lock().unwrap().record(
                                stage,
                                (width, height),
                                eligible_badge,
                                accepted,
                            );
                            if let Some(row) = accepted {
                                break row;
                            }
                        }
                    }
                }
            };
            let initial_row = badge_at(PageKeyStage::FirstFrame, &|row| row > 24);
            send(Control::Focus(true));
            send(Control::PageDown);
            let down_row = badge_at(PageKeyStage::Down, &|row| row + 12 <= initial_row);
            send(Control::PageUp);
            assert!(badge_at(PageKeyStage::Up, &|row| row == initial_row) > down_row);
            drop(input);
            std::io::copy(&mut output, &mut std::io::sink()).unwrap();
        },
        || report_page_key_progress(&progress),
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
    mod activation_frames;
    mod tab_availability;
    mod tab_history;
    mod tab_reload;
    mod tab_zoom;
    mod windowed_viewport;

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
        titles: [Option<(View, String)>; 2],
    }

    impl Pipe {
        fn open(input: ChildStdin, output: BufReader<ChildStdout>) -> Self {
            let per_slot = Extent::new(FIXED.0, FIXED.1).unwrap().rgba_bytes();
            Self::with_budget(input, output, NonZeroUsize::new(2 * per_slot).unwrap())
        }

        fn with_budget(
            mut input: ChildStdin,
            mut output: BufReader<ChildStdout>,
            bytes: NonZeroUsize,
        ) -> Self {
            let session = SessionId::new(1).unwrap();
            split::write_hello(&mut input, session).unwrap();
            input.flush().unwrap();
            assert_eq!(split::read_hello(&mut output).unwrap(), session);
            Self {
                input,
                output,
                session,
                credits: FrameCredits::new(session, bytes),
                titles: [None, None],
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
            let packet = split::read_host_packet(&mut self.output, &mut self.credits)
                .expect("valid AE02 record within slot credits")
                .expect("host did not exit during the test");
            if let HostPacket::Event(event) = &packet
                && let Event::Page(page) = &event.body
                && page.field == PageField::Title
            {
                let i = usize::from(page.view.slot == Slot::B);
                self.titles[i] = Some((page.view, page.text().to_owned()));
            }
            packet
        }

        fn title(&self, view: View) -> Option<&str> {
            self.titles[usize::from(view.slot == Slot::B)]
                .as_ref()
                .filter(|(binding, _)| *binding == view)
                .map(|(_, title)| title.as_str())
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

    mod one_pane;
    mod resize_navigation;
    mod resize_shutdown;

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

    fn open_visible_pair(
        pipe: &mut Pipe,
        ready: impl Fn(&Frame) -> bool,
        require_titles: bool,
    ) -> [Option<Frame>; 2] {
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
        let mut frames = [None, None];
        let mut split = false;
        while !split
            || frames.iter().any(Option::is_none)
            || (require_titles
                && [a, b]
                    .iter()
                    .any(|side| pipe.title(side.view) != Some("Aether")))
        {
            match pipe.next() {
                HostPacket::Event(event) => split |= event.body == Event::Applied(request(3)),
                HostPacket::Frame(frame) => {
                    let route = frame.key().tag.surface;
                    let i = usize::from(route.view.slot == Slot::B);
                    assert_eq!(route, [a, b][i]);
                    assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                    if ready(&frame) {
                        assert!(frames[i].replace(frame).is_none());
                    } else {
                        pipe.ack(frame);
                    }
                }
            }
        }
        frames
    }

    #[test]
    fn actual_split_host_resizes_only_selected_surface_after_its_ack() {
        const RESIZED: (u32, u32) = (640, 90);
        run_host(&["--stream", "--split-v2"], |input, output| {
            let mut pipe = Pipe::open(input, output);
            let a = surface(Slot::A);
            let b = surface(Slot::B);
            let request = |n| RequestId::new(n).unwrap();
            let mut old = open_visible_pair(&mut pipe, painted, false);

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

    #[test]
    fn actual_split_host_resizes_live_slots_in_a_short_series() {
        const WIDE: (u32, u32) = (640, 90);
        run_host(&["--stream", "--split-v2"], |input, output| {
            let mut pipe = Pipe::open(input, output);
            let mut frames = open_visible_pair(&mut pipe, start_card_layout, true);
            let per_slot = Extent::new(FIXED.0, FIXED.1).unwrap().rgba_bytes();
            let mut request_number = 3;
            let mut change = |pipe: &mut Pipe, change| {
                request_number += 1;
                let id = RequestId::new(request_number).unwrap();
                pipe.send(Command::Change(id, change));
                pipe.expect_event_with_credits_held(Event::Applied(id));
            };

            for (turn, (selected, size)) in [(0, WIDE), (1, WIDE), (1, FIXED), (0, FIXED)]
                .into_iter()
                .enumerate()
            {
                let peer = 1 - selected;
                let before = frames[selected].take().unwrap();
                let before_key = before.key();
                let peer_frame = frames[peer].take().unwrap();
                let peer_key = peer_frame.key();
                let peer_extent = peer_frame.extent();
                let peer_title = pipe.title(peer_key.tag.surface.view).unwrap().to_owned();
                assert_eq!(peer_title, "Aether");

                change(&mut pipe, Change::Select(before_key.tag.surface.view));
                let requested = Extent::new(size.0, size.1).unwrap();
                let viewport = Viewport::new(requested, 1.).unwrap();
                assert_eq!(requested.rgba_bytes(), per_slot);
                assert_eq!(pipe.credits.in_flight_bytes(), 2 * per_slot);
                change(&mut pipe, Change::Resize(before_key.tag.surface, viewport));

                // Release only the selected slot. The peer buffer is still owned
                // by this client; its ordinary ACK is independent of the resize.
                pipe.ack(before);
                assert_eq!(pipe.credits.in_flight_bytes(), per_slot);
                let changed = next_frame(&mut pipe);
                let changed_key = changed.key();
                assert_eq!(changed_key.tag.surface.view, before_key.tag.surface.view);
                assert_eq!(
                    changed_key.tag.surface.size.get(),
                    before_key.tag.surface.size.get() + 1,
                );
                assert!(changed_key.tag.sequence > before_key.tag.sequence);
                assert_eq!(changed.extent(), requested);
                assert!(
                    start_card_layout(&changed),
                    "new generation had no matching CSS pixels"
                );
                assert_eq!(pipe.credits.in_flight_bytes(), 2 * per_slot);

                // Show the existing peer again to request a fresh readback; it
                // stays at its old layout and cannot send before its own ACK.
                change(&mut pipe, Change::SetSplit(false));
                change(&mut pipe, Change::SetSplit(true));
                pipe.ack(peer_frame);
                let unchanged = next_frame(&mut pipe);
                assert_eq!(unchanged.key().tag.surface, peer_key.tag.surface);
                assert!(unchanged.key().tag.sequence > peer_key.tag.sequence);
                assert_eq!(unchanged.extent(), peer_extent);
                assert!(
                    start_card_layout(&unchanged),
                    "first peer CSS sample failed: turn={} active={:?} peer={:?} extent={}x{} binding={} size={} sequence={}->{} title_unchanged={} class={}",
                    turn + 1,
                    before_key.tag.surface.view.slot,
                    peer_key.tag.surface.view.slot,
                    peer_extent.width(),
                    peer_extent.height(),
                    peer_key.tag.surface.view.generation.get(),
                    peer_key.tag.surface.size.get(),
                    peer_key.tag.sequence.get(),
                    unchanged.key().tag.sequence.get(),
                    pipe.title(peer_key.tag.surface.view) == Some(peer_title.as_str()),
                    failed_peer_pixel_class(unchanged.rgba(), peer_extent),
                );
                assert_eq!(
                    pipe.title(peer_key.tag.surface.view),
                    Some(peer_title.as_str())
                );
                assert_eq!(pipe.credits.in_flight_bytes(), 2 * per_slot);
                frames[selected] = Some(changed);
                frames[peer] = Some(unchanged);
            }

            for frame in frames.into_iter().flatten() {
                pipe.ack(frame);
            }
            assert_eq!(pipe.credits.in_flight_bytes(), 0);
            pipe.close();
        });
    }

    fn start_card_layout(frame: &Frame) -> bool {
        let extent = frame.extent();
        if (extent.width(), extent.height()) == (640, 90) {
            return reflowed_card(frame);
        }
        (extent.width(), extent.height()) == FIXED
            && painted(frame)
            && fixed_card_rows(frame.rgba(), extent)
    }

    // Describe the first rejected CPU frame from our own fixture without
    // outputting pixels. An alternate signature is not proof of its cause.
    fn failed_peer_pixel_class(rgba: &[u8], extent: Extent) -> &'static str {
        let w = extent.width() as usize;
        let h = extent.height() as usize;
        let canvas = &rgba[..4];
        let known_canvas = matches!(canvas, [243, 243, 247, 255] | [247, 243, 243, 255]);
        if rgba.chunks_exact(4).all(|pixel| pixel == canvas) {
            return if known_canvas {
                "canvas-only"
            } else {
                "uniform-noncanvas"
            };
        }
        let (outer, inner, rows) = match (extent.width(), extent.height()) {
            (640, 90) => (28, 35, h * 2 / 3..h - 3),
            FIXED => (17, 24, h / 3..h * 4 / 5),
            _ => return "unclassified",
        };
        let white = [255; 4];
        if known_canvas
            && rows.step_by(4).any(|y| {
                let pixel = |x: usize| &rgba[(y * w + x) * 4..][..4];
                pixel(outer) == canvas
                    && pixel(w - outer - 1) == canvas
                    && pixel(inner) == white
                    && pixel(w - inner - 1) == white
            })
        {
            "alternate-edge-signature"
        } else {
            "unclassified"
        }
    }

    fn fixed_card_rows(rgba: &[u8], extent: Extent) -> bool {
        let w = extent.width() as usize;
        let h = extent.height() as usize;
        let canvas = &rgba[..4];
        let white = [255; 4];
        // At 320x180 the new 16px layout is narrower than a 640px page
        // scaled down, which would move the 40px border to x=20.
        (h / 3..h * 4 / 5).step_by(4).any(|y| {
            let pixel = |x: usize| &rgba[(y * w + x) * 4..][..4];
            pixel(13) == canvas
                && pixel(w - 14) == canvas
                && pixel(19) == white
                && pixel(w - 20) == white
        })
    }

    #[test]
    fn fixed_cpu_pixel_boundary_rejects_scaled_down_wide_layout() {
        let extent = Extent::new(FIXED.0, FIXED.1).unwrap();
        let card = |margin: usize| {
            let w = extent.width() as usize;
            let h = extent.height() as usize;
            let mut rgba = [243, 243, 247, 255].repeat(w * h);
            for row in rgba.chunks_exact_mut(w * 4).skip(55) {
                row[margin * 4..(w - margin) * 4].fill(255);
            }
            rgba
        };
        assert!(!fixed_card_rows(&card(20), extent));
        assert!(fixed_card_rows(&card(16), extent));
        assert_eq!(
            failed_peer_pixel_class(&card(20), extent),
            "alternate-edge-signature"
        );
        let blank = [243, 243, 247, 255].repeat(extent.rgba_bytes() / 4);
        assert_eq!(failed_peer_pixel_class(&blank, extent), "canvas-only");
        let mut clear = vec![0; extent.rgba_bytes()];
        assert_eq!(failed_peer_pixel_class(&clear, extent), "uniform-noncanvas");
        clear[8] = 1;
        assert_eq!(failed_peer_pixel_class(&clear, extent), "unclassified");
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
        assert_eq!(
            failed_peer_pixel_class(&card(32), extent),
            "alternate-edge-signature"
        );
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

    #[test]
    fn actual_ae02_reopening_the_last_slot_does_not_publish_closed_pixels() {
        run_host(&["--stream", "--split-v2"], |input, output| {
            let mut pipe = Pipe::open(input, output);
            let a = surface(Slot::A);
            let id = |n| RequestId::new(n).unwrap();
            pipe.send(Command::Change(id(1), Change::Open(a.view)));
            pipe.until_event(Event::Applied(id(1)));

            let (mut start, mut initial_frame) = (None, None);
            while start.is_none() || initial_frame.is_none() {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body
                            && page.view == a.view
                            && page.field == PageField::Url
                            && is_start(page.text())
                        {
                            start = Some(page.text().to_owned());
                        }
                    }
                    HostPacket::Frame(frame) => {
                        assert_eq!(frame.key().tag.surface, a);
                        if painted(&frame) {
                            assert!(initial_frame.replace(frame).is_none());
                        } else {
                            pipe.ack(frame);
                        }
                    }
                }
            }
            let start = start.unwrap();
            let about = format!("{start}about");
            let focus = Focus {
                generation: FocusGeneration::new(1).unwrap(),
                target: Some(a.view),
            };
            pipe.send(Command::SetFocus(focus));
            pipe.expect_event_with_credits_held(Event::FocusConfirmed(focus));

            let initial_frame = initial_frame.unwrap();
            let mut point = link(&initial_frame);
            pipe.ack(initial_frame);
            if point.is_none() {
                pointer(&mut pipe, a, focus.generation, b'W', 75., 125., -420.);
            }
            while point.is_none() {
                let frame = next_frame(&mut pipe);
                assert_eq!(frame.key().tag.surface, a);
                point = link(&frame);
                pipe.ack(frame);
            }
            let (x, y) = point.unwrap();
            for action in [b'M', b'D', b'U'] {
                pointer(&mut pipe, a, focus.generation, action, x, y, 0.);
            }

            let (mut arrived, mut old) = (false, None);
            while !arrived || old.is_none() {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body
                            && page.view == a.view
                            && page.field == PageField::Url
                        {
                            arrived |= page.text() == about;
                        }
                    }
                    HostPacket::Frame(frame) => {
                        assert_eq!(frame.key().tag.surface, a);
                        if painted(&frame) && about_badge(&frame) {
                            assert!(old.replace(frame).is_none());
                        } else {
                            pipe.ack(frame);
                        }
                    }
                }
            }

            let old = old.unwrap();
            let mut sequence = old.key().tag.sequence;
            let replacement = Surface {
                view: View {
                    generation: BindingGeneration::new(2).unwrap(),
                    ..a.view
                },
                ..a
            };
            // There is no peer: a new WebView reuses the empty host's context,
            // but only the old generation's exact ACK retires its old lease.
            for (request, change) in [
                (id(2), Change::Close(a.view)),
                (id(3), Change::Open(replacement.view)),
            ] {
                pipe.send(Command::Change(request, change));
                pipe.expect_event_with_credits_held(Event::Applied(request));
            }
            pipe.ack(old);

            let (mut at_start, mut start_painted) = (false, false);
            while !at_start || !start_painted {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body
                            && page.field == PageField::Url
                        {
                            assert_eq!(page.view, replacement.view);
                            assert_eq!(page.text(), start);
                            at_start = true;
                        }
                    }
                    HostPacket::Frame(frame) => {
                        assert_eq!(frame.key().tag.surface, replacement);
                        assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                        assert!(frame.key().tag.sequence > sequence);
                        sequence = frame.key().tag.sequence;
                        // An initial blank can precede layout; the closed
                        // document must never be published under the new tag.
                        assert!(
                            !about_badge(&frame),
                            "closed About pixels in replacement frame sequence={}",
                            sequence.get()
                        );
                        start_painted |= start_card_layout(&frame);
                        pipe.ack(frame);
                    }
                }
            }
            assert_eq!(pipe.credits.in_flight_bytes(), 0);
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
