use browser_engine::BrowserEngine;
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[path = "support/http.rs"]
mod http;

fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut engine = engine_servo::create();
    engine.open_local(listener.local_addr().unwrap().port().try_into().unwrap());
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut painted = false;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((stream, _)) => http::respond(stream).unwrap(),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => (),
            Err(e) => panic!("{e}"),
        }
        engine.tick();
        if let Some(frame) = engine.take_frame() {
            let background = frame
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| **p == [18, 24, 39, 255])
                .count();
            painted = background > 320 * 90 && background < 320 * 180;
        }
        if engine.title().as_deref() == Some("Aether: Servo DOM ready") && painted {
            engine.close();
            assert!(engine.title().is_none());
            assert!(engine.take_frame().is_none());
            engine.shutdown();
            println!("Aether: Servo DOM ready; 320x180 non-uniform frame; shutdown complete");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "fixture timeout: title={:?}, painted={painted}",
        engine.title()
    );
}
