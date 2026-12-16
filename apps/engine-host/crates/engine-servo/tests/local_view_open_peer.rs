#![cfg(feature = "local-views")]

use browser_engine::BrowserEngine;
use engine_servo::local_views::{LocalViewPair, PeerOpenError, Slot};
use engine_servo::{Action, Engine};
use std::io::ErrorKind;
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[path = "../../../examples/support/http.rs"]
mod http;

const SIZE: (u32, u32) = (480, 270);
const SCALE: f32 = 1.5;
const READY: &str = "Aether: Servo DOM ready";

fn wait_for(
    listener: &TcpListener,
    expected: &str,
    mut observe: impl FnMut() -> (Option<String>, Option<Vec<u8>>),
) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                http::respond(socket).unwrap();
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("local fixture: {error}"),
        }
        let (title, frame) = observe();
        if let Some(frame) = frame {
            assert_eq!(frame.len(), (SIZE.0 * SIZE.1 * 4) as usize);
            if title.as_deref() == Some(expected)
                && frame.as_chunks::<4>().0.contains(&[18, 24, 39, 255])
            {
                println!("{expected} {}x{}", SIZE.0, SIZE.1);
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "expected {expected}, got {title:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn type_into_field(engine: &Engine, value: &str) {
    for action in [Action::Move, Action::Down, Action::Up] {
        engine.pointer(140., 17., SCALE, action);
    }
    engine.text(value);
}

#[test]
fn attaching_peer_keeps_the_live_engine_and_document() {
    let mut engine = match LocalViewPair::from_active(engine_servo::create()) {
        Err((engine, reason)) => {
            assert_eq!(reason, PeerOpenError::NoVisibleLocalView);
            assert!(engine.title().is_none());
            *engine
        }
        Ok(pair) => {
            pair.shutdown();
            panic!("an unopened engine cannot attach a peer");
        }
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();

    engine.open_local(port);
    engine.focus(true);
    assert!(engine.resize(SIZE.0, SIZE.1, SCALE));
    wait_for(&listener, READY, || {
        engine.tick();
        (engine.title(), engine.take_frame())
    });
    type_into_field(&engine, "a");
    wait_for(&listener, "Input: Servoa", || {
        engine.tick();
        (engine.title(), engine.take_frame())
    });

    let mut pair = match LocalViewPair::from_active(engine) {
        Ok(pair) => pair,
        Err((engine, reason)) => {
            engine.shutdown();
            panic!("could not attach a local peer: {reason:?}");
        }
    };
    assert_eq!(pair.selected(), Slot::First);
    assert!(pair.focused(Slot::First));
    assert!(!pair.focused(Slot::Second));
    assert_eq!(pair.active().title().as_deref(), Some("Input: Servoa"));

    let observe_pair = |pair: &mut LocalViewPair| {
        pair.tick().expect("active software surface");
        (pair.active().title(), pair.active().take_frame())
    };
    // Do not click again. The original form focus, caret and size must survive.
    pair.active().text("c");
    wait_for(&listener, "Input: Servoac", || observe_pair(&mut pair));

    pair.select(Slot::Second).unwrap();
    wait_for(&listener, READY, || observe_pair(&mut pair));
    type_into_field(pair.active(), "b");
    wait_for(&listener, "Input: Servob", || observe_pair(&mut pair));

    pair.select(Slot::First).unwrap();
    wait_for(&listener, "Input: Servoac", || observe_pair(&mut pair));
    pair.shutdown();
}
