//! Exercise the existing local fixture's hit target at fixed CSS coordinates.
use browser_engine::BrowserEngine;
use engine_servo::{Action, Engine};
use std::io;
use std::net::TcpListener;
use std::num::NonZeroU16;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

#[path = "support/http.rs"]
mod http;

type PageState = (&'static str, [u8; 4]);

const START: PageState = ("Aether: Servo DOM ready", [18, 24, 39, 255]);
const LOGICAL_POINT: (f32, f32) = (319.5, 179.5);

fn wait_for_paint(engine: &mut Engine, size: (u32, u32), state: PageState) {
    let (width, height) = size;
    let (title, color) = state;
    let bytes = (width * height * 4) as usize;
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        engine.tick();
        if let Some(frame) = engine.take_frame()
            && frame.len() == bytes
            && engine.title().as_deref() == Some(title)
            && frame.as_chunks::<4>().0.contains(&color)
        {
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "did not paint {title:?} at {width}x{height}; current title: {:?}",
            engine.title()
        );
        engine.wait(remaining.min(Duration::from_millis(10)));
    }
}

fn probe(port: NonZeroU16) {
    let mut engine = engine_servo::create();
    engine.open_local(port);
    engine.focus(true);

    let mut before = START;
    for (size, scale, after) in [
        ((320, 180), 1.0, ("Latency: green", [16, 204, 85, 255])),
        ((480, 270), 1.5, ("Latency: blue", [0, 170, 255, 255])),
        ((640, 360), 2.0, START),
    ] {
        assert!(engine.resize(size.0, size.1, scale));
        wait_for_paint(&mut engine, size, before);
        // Keep the 320x180 CSS viewport and use the exact same point in it.
        // The small bottom-right marker updates both DOM title and body pixels.
        for action in [Action::Move, Action::Down, Action::Up] {
            engine.pointer(LOGICAL_POINT.0, LOGICAL_POINT.1, scale, action);
        }
        wait_for_paint(&mut engine, size, after);
        println!("scale={scale} frame={}x{} {}", size.0, size.1, after.0);
        before = after;
    }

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
    println!("HiDPI input and shutdown passed");
    Ok(())
}
