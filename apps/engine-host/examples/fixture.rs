use browser_engine::BrowserEngine;
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[path = "support/http.rs"]
mod http;

use std::io::{self, Read, Write};
fn packet(tag: u8, data: &[u8]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(&[tag])?;
    out.write_all(&(data.len() as u32).to_le_bytes())?;
    out.write_all(data)?;
    out.flush()
}
fn main() {
    let stream = std::env::args().nth(1).as_deref() == Some("--stream");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = http::respond(stream);
        }
    });
    let mut engine = engine_servo::create();
    engine.open_local(port);
    let (tx, rx) = std::sync::mpsc::channel();
    if stream {
        println!("AE01");
        let wake = engine.notifier();
        std::thread::spawn(move || {
            let _ = io::stdin().read_exact(&mut [0]);
            let _ = tx.send(());
            wake();
        });
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut painted = false;
    while stream || Instant::now() < deadline {
        if rx.try_recv().is_ok() {
            break;
        }
        engine.tick();
        for event in engine.events() {
            if stream {
                if packet(b'E', format!("{event:?}").as_bytes()).is_err() {
                    engine.shutdown();
                    return;
                }
            } else {
                eprintln!("{event:?}");
            }
            if let engine_servo::Event::Error(reason) = event {
                panic!("{reason}");
            }
        }
        if let Some(frame) = engine.take_frame() {
            if stream && packet(b'F', &frame).is_err() {
                break;
            }
            let background = frame
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| **p == [18, 24, 39, 255])
                .count();
            painted = background > 320 * 90 && background < 320 * 180;
        }
        if !stream && engine.title().as_deref() == Some("Aether: Servo DOM ready") && painted {
            engine.close();
            assert!(engine.title().is_none());
            assert!(engine.take_frame().is_none());
            engine.shutdown();
            println!("Aether: Servo DOM ready; 320x180 non-uniform frame; shutdown complete");
            return;
        }
        engine.wait(if stream {
            Duration::from_secs(60)
        } else {
            deadline.saturating_duration_since(Instant::now())
        });
    }
    if stream {
        engine.shutdown();
        return;
    }
    panic!(
        "fixture timeout: title={:?}, painted={painted}",
        engine.title()
    );
}
