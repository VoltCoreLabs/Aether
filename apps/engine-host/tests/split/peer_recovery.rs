//! Production Servo paint must retire a quarantined producer before a fresh
//! screenshot can be offered for the same returning view.
use crate::reveal_readback::{Binding, Readback, Reply, RevealMark, RevealStep};
use browser_engine::BrowserEngine;
use engine_servo::local_views::{LocalViewPair, Slot as EngineSlot};
use engine_servo::{Action, Event as ServoEvent};
use render_bridge::split::{BindingGeneration, Extent, SizeGeneration, Slot, Surface, View};
use std::cell::Cell;
use std::io;
use std::net::TcpListener;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[path = "../../examples/support/http.rs"]
mod http;

const A: EngineSlot = EngineSlot::First;
const B: EngineSlot = EngineSlot::Second;
const LIMIT: Duration = Duration::from_secs(10);
const A_EXTENT: (u32, u32) = (640, 90);

struct Fixture {
    listener: TcpListener,
    pair: LocalViewPair,
}

impl Fixture {
    fn open() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port().try_into().unwrap();
        Self {
            listener,
            pair: LocalViewPair::open(port).expect("two owned software WebViews"),
        }
    }

    fn until<T>(
        &mut self,
        label: &str,
        mut check: impl FnMut(&mut LocalViewPair) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + LIMIT;
        loop {
            for _ in 0..4 {
                match self.listener.accept() {
                    Ok((socket, _)) => {
                        socket.set_nonblocking(false).unwrap();
                        let _ = http::respond(socket);
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) => panic!("owned loopback fixture: {error}"),
                }
            }
            for event in self
                .pair
                .tick()
                .unwrap()
                .into_iter()
                .chain(self.pair.active().events())
            {
                assert!(!matches!(event, ServoEvent::Error(_)), "{event:?}");
            }
            if let Some(result) = check(&mut self.pair) {
                return result;
            }
            assert!(Instant::now() < deadline, "{label}");
            self.pair.active().wait(Duration::from_millis(10));
        }
    }
}

fn fixture_pixels(rgba: &[u8]) -> bool {
    let (pixels, remainder) = rgba.as_chunks::<4>();
    remainder.is_empty()
        && pixels
            .iter()
            .filter(|pixel| **pixel == [18, 24, 39, 255])
            .count()
            > pixels.len() / 4
}

fn visible_a(pair: &LocalViewPair, binding: Binding) -> Option<Binding> {
    (pair.visible_slot_extent(A) == Some((binding.extent.width(), binding.extent.height())))
        .then_some(binding)
}

#[test]
fn actual_returning_view_paints_to_retire_its_quarantined_readback() {
    let mut fixture = Fixture::open();
    fixture.pair.set_split(true).unwrap();
    assert!(
        fixture
            .pair
            .resize_visible_slot(A, A_EXTENT.0, A_EXTENT.1, 1.)
            .unwrap()
    );
    fixture.pair.select(B).unwrap();
    fixture.pair.active().focus(true);
    let mut seen_a = false;
    fixture.until("both original local views must paint", |pair| {
        if let Some(frame) = pair.take_slot_frame(A).unwrap() {
            assert_eq!((frame.width, frame.height), A_EXTENT);
            seen_a |= fixture_pixels(&frame.rgba);
        }
        let b = pair.take_slot_frame(B).unwrap();
        (seen_a
            && b.is_some_and(|frame| fixture_pixels(&frame.rgba))
            && pair.active().title().as_deref() == Some("Aether: Servo DOM ready"))
        .then_some(())
    });
    let binding = Binding {
        surface: Surface {
            view: View {
                slot: Slot::A,
                generation: BindingGeneration::new(1).unwrap(),
            },
            size: SizeGeneration::new(2).unwrap(),
        },
        extent: Extent::new(A_EXTENT.0, A_EXTENT.1).unwrap(),
    };
    let old_mark = RevealMark {
        binding,
        visibility: 1,
    };
    let reply: Reply<Option<(u32, u32)>> = Reply::default();
    let old_extent = Rc::new(Cell::new(None));
    let observed = Rc::clone(&old_extent);
    let sink = Rc::clone(&reply);
    assert!(fixture.pair.request_ready_slot_screenshot(A, move |image| {
        let dimensions = image.map(|frame| frame.dimensions());
        observed.set(dimensions);
        sink.replace(Some(dimensions));
    }));
    let start = Instant::now();
    let mut old = Readback::new(old_mark, start, LIMIT, reply);
    // No A paint between starting the actual producer and hiding it. Move
    // only the host's deadline clock; the callback and pixels must come from Servo.
    fixture.pair.set_split(false).unwrap();
    assert_eq!(fixture.pair.visible_slot_extent(A), None);
    assert!(matches!(
        old.advance(
            start + LIMIT,
            visible_a(&fixture.pair, binding),
            None,
            |_| { panic!("quarantined hidden A must not paint") }
        )
        .unwrap(),
        RevealStep::Quarantined
    ));

    // The active B keeps its real input route and independent frame while A
    // still owns the cancelled job. Do not select or refocus B again.
    for action in [Action::Move, Action::Down, Action::Up] {
        fixture.pair.active().pointer(140., 17., 1., action);
    }
    fixture.pair.active().text("q");
    fixture.until(
        "B must accept normal local input during quarantine",
        |pair| {
            assert!(pair.focused(B) && !pair.focused(A));
            assert!(pair.take_slot_frame(A).unwrap().is_none());
            let next_b = pair
                .take_slot_frame(B)
                .unwrap()
                .is_some_and(|frame| fixture_pixels(&frame.rgba));
            (next_b && pair.active().title().as_deref() == Some("Input: Servoq")).then_some(())
        },
    );
    assert_eq!(old_extent.get(), None);

    fixture.pair.set_split(true).unwrap();
    assert_eq!(fixture.pair.visible_slot_extent(A), Some(A_EXTENT));
    let fresh_mark = RevealMark {
        binding,
        visibility: 2,
    };
    let returning = Instant::now();
    fixture.until(
        "the original Servo callback must retire during visible paint",
        |pair| {
            let at = start + LIMIT + returning.elapsed();
            match old
                .advance(
                    at,
                    visible_a(pair, binding),
                    Some(fresh_mark),
                    |publishing| {
                        assert!(!publishing, "old pixels must never become current");
                        pair.drain_slot_screenshot(A).map_err(io::Error::other)
                    },
                )
                .unwrap()
            {
                RevealStep::Pending => None,
                RevealStep::Retired => Some(()),
                _ => panic!("an old producer was not retired cleanly"),
            }
        },
    );
    assert_eq!(
        old_extent.get(),
        Some(A_EXTENT),
        "a producer drop or error is not actual A paint"
    );
    assert!(fixture.pair.focused(B) && !fixture.pair.focused(A));
    assert_eq!(
        fixture.pair.active().title().as_deref(),
        Some("Input: Servoq")
    );

    let fresh_reply = Reply::default();
    let sink = Rc::clone(&fresh_reply);
    assert!(fixture.pair.request_ready_slot_screenshot(A, move |image| {
        sink.replace(Some(
            image.map(|frame| (frame.dimensions(), frame.into_raw())),
        ));
    }));
    let mut fresh = Readback::new(fresh_mark, Instant::now(), LIMIT, fresh_reply);
    let (extent, rgba) =
        fixture.until(
            "fresh fenced A must draw actual local CSS",
            |pair| match fresh
                .advance(
                    Instant::now(),
                    visible_a(pair, binding),
                    Some(fresh_mark),
                    |publishing| {
                        assert!(publishing);
                        pair.paint_pending_slot_screenshot(A)
                            .map_err(io::Error::other)
                    },
                )
                .unwrap()
            {
                RevealStep::Pending => None,
                RevealStep::Ready(image) => Some(image.expect("fresh Servo pixels")),
                _ => panic!("new visible request did not complete as current"),
            },
        );
    assert_eq!(extent, A_EXTENT);
    assert!(fixture_pixels(&rgba));
    fixture.pair.shutdown();
}
