//! Exercise two live local documents through the same Engine, not two Servo processes.
use browser_engine::BrowserEngine;
use engine_servo::local_views::{LocalViewPair, Slot};
use engine_servo::{Action, Engine, Event};
use std::io::ErrorKind;
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[path = "../../../examples/support/http.rs"]
mod http;

const READY: &str = "Aether: Servo DOM ready";

fn wait_for(pair: &mut LocalViewPair, listener: &TcpListener, title: &str, size: (u32, u32)) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        // Serve the repository fixture here so no test thread outlives the pair.
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                http::respond(socket).unwrap();
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("fixture: {error}"),
        }
        let inactive = pair.tick().unwrap();
        let engine = pair.active();
        for event in inactive.into_iter().chain(engine.events()) {
            match event {
                Event::Error(error) => panic!("Servo: {error}"),
                Event::Url(url) => {
                    assert_eq!(
                        url.as_str(),
                        format!("http://{}/", listener.local_addr().unwrap())
                    );
                }
                _ => {}
            }
        }
        if let Some(frame) = engine.take_frame() {
            assert_eq!(frame.len(), (size.0 * size.1 * 4) as usize);
            if engine.title().as_deref() == Some(title)
                && frame.as_chunks::<4>().0.contains(&[18, 24, 39, 255])
            {
                println!("{:?} {title} {}x{}", pair.selected(), size.0, size.1);
                return;
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "expected {title}, got {:?}",
            engine.title()
        );
        engine.wait(remaining.min(Duration::from_millis(20)));
    }
}

fn verify_remaining(mut engine: Engine, slot: Slot, before: &str, size: (u32, u32)) {
    assert_eq!(engine.title().as_deref(), Some(before));
    engine.text("x");
    let expected = format!("{before}x");
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        engine.tick();
        for event in engine.events() {
            match event {
                Event::Error(error) => panic!("remaining Servo view: {error}"),
                Event::Url(url) => panic!("remaining view navigated after its peer closed: {url}"),
                _ => {}
            }
        }
        if let Some(frame) = engine.take_frame() {
            assert_eq!(frame.len(), (size.0 * size.1 * 4) as usize);
            if engine.title().as_deref() == Some(expected.as_str())
                && frame.as_chunks::<4>().0.contains(&[18, 24, 39, 255])
            {
                println!("kept {slot:?}: {expected}, {}x{}", size.0, size.1);
                engine.shutdown();
                return;
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "expected continued input on {slot:?}, got {:?}",
            engine.title()
        );
        engine.wait(remaining.min(Duration::from_millis(20)));
    }
}

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args().skip(1);
    let flag = args.next();
    let keep = match (flag.as_deref(), args.next()) {
        (None, None) => None,
        (Some("--keep-first"), None) => Some(Slot::First),
        (Some("--keep-second"), None) => Some(Slot::Second),
        _ => return Err("usage: local_views [--keep-first|--keep-second]"),
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let mut pair = LocalViewPair::open(port)?;
    assert_eq!(pair.selected(), Slot::First);

    let pages = [
        (Slot::First, (640, 360), 2., "a", "c"),
        (Slot::Second, (480, 270), 1.5, "b", "d"),
    ];
    for (slot, size, scale, value, _) in pages {
        pair.select(slot)?;
        assert_eq!(pair.focused(Slot::First), slot == Slot::First);
        assert_eq!(pair.focused(Slot::Second), slot == Slot::Second);
        assert!(pair.resize(size.0, size.1, scale));
        wait_for(&mut pair, &listener, READY, size);
        for action in [Action::Move, Action::Down, Action::Up] {
            pair.active().pointer(140., 17., scale, action);
        }
        pair.active().text(value);
        wait_for(&mut pair, &listener, &format!("Input: Servo{value}"), size);
    }
    for (slot, size, _, value, next) in pages {
        pair.select(slot)?;
        assert_eq!(pair.focused(Slot::First), slot == Slot::First);
        assert_eq!(pair.focused(Slot::Second), slot == Slot::Second);
        wait_for(&mut pair, &listener, &format!("Input: Servo{value}"), size);
        // No second click: the original input and its caret must still exist.
        pair.active().text(next);
        wait_for(
            &mut pair,
            &listener,
            &format!("Input: Servo{value}{next}"),
            size,
        );
    }
    if let Some(slot) = keep {
        let (_, size, _, value, next) = pages
            .into_iter()
            .find(|(candidate, ..)| *candidate == slot)
            .expect("slot fixture");
        pair.select(slot)?;
        assert!(pair.focused(slot));
        let before = format!("Input: Servo{value}{next}");
        wait_for(&mut pair, &listener, &before, size);
        verify_remaining(pair.into_active(), slot, &before, size);
    } else {
        pair.shutdown();
    }
    println!("local view pair shut down");
    Ok(())
}
