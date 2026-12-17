#![cfg(feature = "local-views")]

use browser_engine::BrowserEngine;
use engine_servo::Event;
use engine_servo::local_views::{LocalViewPair, Slot};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

const SIZES: [(u32, u32); 2] = [(320, 180), (240, 160)];

struct Pages {
    listener: TcpListener,
    documents: usize,
}

impl Pages {
    fn serve_one(&mut self) {
        let (mut socket, _) = match self.listener.accept() {
            Ok(connection) => connection,
            Err(error) if error.kind() == ErrorKind::WouldBlock => return,
            Err(error) => panic!("local fixture: {error}"),
        };
        socket.set_nonblocking(false).unwrap();
        let limit = Some(Duration::from_secs(2));
        socket.set_read_timeout(limit).unwrap();
        socket.set_write_timeout(limit).unwrap();
        let mut lines = BufReader::new((&socket).take(8192)).lines();
        let request = lines.next().unwrap().unwrap();
        assert!(lines.any(|line| line.unwrap().is_empty()));
        let body = if request.starts_with("GET / HTTP/1.") {
            self.documents += 1;
            // Each document animates one color channel, independently of focus.
            let (light, dark) = match self.documents {
                1 => ("#ff0000", "#800000"),
                2 => ("#0000ff", "#000080"),
                _ => panic!("switching reloaded a document"),
            };
            format!(
                r#"<!doctype html><title>Local</title><style>html {{background:{light}}}</style>
                <script>
                let light = true;
                setInterval(() => {{
                    light = !light;
                    document.documentElement.style.backgroundColor = light ? '{light}' : '{dark}';
                }}, 120);
                </script>"#
            )
        } else {
            String::new()
        };
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nCache-Control: no-store\r\nContent-Type: text/html\r\n\
             Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }
}

fn expect_motion(pair: &mut LocalViewPair, pages: &mut Pages, selected: Slot, split: bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = [0u8; 2];
    loop {
        pages.serve_one();
        let peer_events = pair.tick().unwrap();
        for event in peer_events.into_iter().chain(pair.active().events()) {
            assert!(!matches!(event, Event::Error(_)), "Servo reported an error");
        }
        assert_eq!(pair.selected(), selected);
        for (index, slot) in [Slot::First, Slot::Second].into_iter().enumerate() {
            assert_eq!(pair.focused(slot), slot == selected);
            let frame = pair.take_slot_frame(slot).unwrap();
            if !split && slot != selected {
                assert!(frame.is_none());
                continue;
            }
            let Some(frame) = frame else { continue };
            assert_eq!(frame.slot, slot);
            let (width, height) = SIZES[index];
            assert_eq!((frame.width, frame.height), (width, height));
            assert_eq!(frame.rgba.len(), (width * height * 4) as usize);
            let center = ((height / 2 * width + width / 2) * 4) as usize;
            match (slot, &frame.rgba[center..center + 4]) {
                (Slot::First, [255, 0, 0, 255]) | (Slot::Second, [0, 0, 255, 255]) => {
                    seen[index] |= 1
                }
                (Slot::First, [128, 0, 0, 255]) | (Slot::Second, [0, 0, 128, 255]) => {
                    seen[index] |= 2
                }
                (Slot::First, [0, 0, 128 | 255, 255]) | (Slot::Second, [128 | 255, 0, 0, 255]) => {
                    panic!("frame belongs to the opposite slot");
                }
                _ => {} // A newly opened surface may still be blank.
            }
            assert!(pair.take_slot_frame(slot).unwrap().is_none());
        }
        if seen == [3, 3] || (!split && seen.contains(&3)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "selected={selected:?} split={split} colors={seen:?}"
        );
        pair.active().wait(Duration::from_millis(10));
    }
}

#[derive(Default)]
struct FirstLocalViewReady {
    title_matches: bool,
    url_matches: bool,
}

impl FirstLocalViewReady {
    fn record_title(&mut self, title: Option<&str>) {
        self.title_matches = title == Some("Local");
    }

    fn record_url(&mut self, current: &str, expected: &str) {
        self.url_matches = current == expected;
    }

    fn is_ready(&self) -> bool {
        self.title_matches && self.url_matches
    }
}

#[test]
fn first_local_view_waits_for_title_and_url_in_either_order() {
    const EXPECTED: &str = "http://127.0.0.1:41234/";
    for title_first in [true, false] {
        let mut ready = FirstLocalViewReady::default();
        assert!(!ready.is_ready());
        if title_first {
            ready.record_title(Some("Local"));
        } else {
            ready.record_url(EXPECTED, EXPECTED);
        }
        assert!(!ready.is_ready());
        if title_first {
            ready.record_url(EXPECTED, EXPECTED);
        } else {
            ready.record_title(Some("Local"));
        }
        assert!(ready.is_ready());
    }
}

#[test]
fn first_local_view_requires_the_current_exact_own_url() {
    const EXPECTED: &str = "http://127.0.0.1:41234/";
    let mut ready = FirstLocalViewReady::default();
    ready.record_title(Some("Local"));
    for other in ["http://127.0.0.1:41235/", "http://127.0.0.1:41234/about"] {
        ready.record_url(EXPECTED, EXPECTED);
        assert!(ready.is_ready());
        ready.record_url(other, EXPECTED);
        assert!(!ready.is_ready());
    }
}

#[test]
fn two_live_surfaces_keep_slot_identity_and_only_one_focus() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let expected_url = format!("http://127.0.0.1:{port}/");
    let mut pages = Pages {
        listener,
        documents: 0,
    };
    let mut engine = engine_servo::create();
    engine.open_local(port);
    engine.focus(true);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut ready = FirstLocalViewReady::default();
    while !ready.is_ready() {
        assert!(
            Instant::now() < deadline,
            "initial local page timed out: title_matches={} url_matches={}",
            ready.title_matches,
            ready.url_matches
        );
        pages.serve_one();
        engine.tick();
        // Servo can report a title before it updates the active history URL.
        // Match the newest URL, like the origin check in from_active.
        for event in engine.events() {
            match event {
                Event::Url(url) => ready.record_url(url.as_str(), &expected_url),
                Event::Error(_) => panic!("Servo reported an error"),
                _ => {}
            }
        }
        ready.record_title(engine.title().as_deref());
        let _ = engine.take_frame();
        engine.wait(Duration::from_millis(10));
    }
    let mut pair = match LocalViewPair::from_active(engine) {
        Ok(pair) => pair,
        Err((engine, reason)) => {
            engine.shutdown();
            panic!("local peer failed: {reason:?}");
        }
    };
    // No tick has delivered a frame from the new peer yet.
    pair.set_split(true).unwrap();
    assert!(pair.take_slot_frame(Slot::Second).unwrap().is_none());
    pair.set_split(false).unwrap();
    expect_motion(&mut pair, &mut pages, Slot::First, false);
    // Give the peer a distinct surface size before showing both documents.
    pair.select(Slot::Second).unwrap();
    assert!(pair.resize(SIZES[1].0, SIZES[1].1, 1.0));
    pair.select(Slot::First).unwrap();
    pair.active().focus(false);
    pair.set_split(true).unwrap();
    assert!(!pair.focused(Slot::First) && !pair.focused(Slot::Second));
    pair.active().focus(true);
    expect_motion(&mut pair, &mut pages, Slot::First, true);

    // Selection while hidden must not reveal either document or focus a view.
    pair.active().hide();
    for selected in [Slot::First, Slot::Second] {
        pair.select(selected).unwrap();
        pair.tick().unwrap();
        assert_eq!(pair.selected(), selected);
        for slot in [Slot::First, Slot::Second] {
            assert!(!pair.focused(slot));
            assert!(pair.take_slot_frame(slot).unwrap().is_none());
        }
    }
    pair.active().show();
    expect_motion(&mut pair, &mut pages, Slot::Second, true);
    pair.select(Slot::First).unwrap();
    expect_motion(&mut pair, &mut pages, Slot::First, true);
    pair.select(Slot::Second).unwrap();
    expect_motion(&mut pair, &mut pages, Slot::Second, true);
    pair.active().hide();
    pair.set_split(false).unwrap();
    for slot in [Slot::First, Slot::Second] {
        assert!(!pair.focused(slot));
        assert!(pair.take_slot_frame(slot).unwrap().is_none());
    }
    pair.active().show();
    expect_motion(&mut pair, &mut pages, Slot::Second, false);
    pair.select(Slot::First).unwrap();
    expect_motion(&mut pair, &mut pages, Slot::First, false);
    assert_eq!(pages.documents, 2);
    pair.shutdown();
}
