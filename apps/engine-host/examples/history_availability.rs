//! Observe Servo history availability through the existing local fixture.
use browser_engine::BrowserEngine;
use engine_servo::{Engine, HistoryAvailability};
use std::io;
use std::net::TcpListener;
use std::num::NonZeroU16;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/http.rs"]
mod http;

const INITIAL: HistoryAvailability = HistoryAvailability {
    back: false,
    forward: false,
};
const BACK_ONLY: HistoryAvailability = HistoryAvailability {
    back: true,
    forward: false,
};
const FORWARD_ONLY: HistoryAvailability = HistoryAvailability {
    back: false,
    forward: true,
};

fn wait_for(engine: &mut Engine, phase: &str, ready: impl Fn(&Engine) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        engine.tick();
        let _ = engine.take_frame();
        if ready(engine) {
            let availability = engine.history_availability().expect("visible history");
            println!(
                "{phase}: back={}, forward={}",
                availability.back, availability.forward
            );
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "history timeout at {phase}: {:?}",
            engine.history_availability()
        );
        engine.wait(remaining.min(Duration::from_millis(10)));
    }
}

fn probe(port: NonZeroU16) {
    let mut engine = engine_servo::create();
    assert_eq!(engine.history_availability(), None);
    engine.open_local(port);
    wait_for(&mut engine, "initial", |engine| {
        engine.history_availability() == Some(INITIAL)
            && engine.title().as_deref() == Some("Aether: Servo DOM ready")
    });

    let fragment = format!("http://127.0.0.1:{port}/#more").parse().unwrap();
    assert!(engine.navigate(fragment));
    wait_for(&mut engine, "fragment", |engine| {
        engine.history_availability() == Some(BACK_ONLY)
    });

    engine.go_back();
    wait_for(&mut engine, "back", |engine| {
        engine.history_availability() == Some(FORWARD_ONLY)
    });

    engine.go_forward();
    wait_for(&mut engine, "forward", |engine| {
        engine.history_availability() == Some(BACK_ONLY)
    });

    engine.hide();
    assert_eq!(engine.history_availability(), None);
    println!("hidden: no visible history snapshot");
    engine.show();
    assert_eq!(engine.history_availability(), Some(BACK_ONLY));
    println!("shown: retained snapshot");

    engine.close();
    assert_eq!(engine.history_availability(), None);
    println!("closed: no history snapshot");
    engine.shutdown();
}

fn main() -> io::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = NonZeroU16::new(listener.local_addr()?.port()).expect("bound port");
    listener.set_nonblocking(true)?;
    thread::scope(|scope| {
        let (stop, done) = mpsc::channel::<()>();
        let fixture = scope.spawn(move || {
            while let Err(RecvTimeoutError::Timeout) = done.recv_timeout(Duration::from_millis(5)) {
                if let Ok((stream, _)) = listener.accept()
                    && stream.set_nonblocking(false).is_ok()
                {
                    let _ = http::respond(stream);
                }
            }
        });
        probe(port);
        drop(stop);
        fixture.join().expect("local fixture worker");
    });
    println!("local history availability and shutdown passed");
    Ok(())
}
