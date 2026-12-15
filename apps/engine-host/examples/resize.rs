use browser_engine::BrowserEngine;
use std::time::{Duration, Instant};
#[path = "support/http.rs"]
mod http;
fn cycles(args: &[String]) -> Result<u32, &'static str> {
    match args {
        [] => Ok(3),
        [flag, n] if flag == "--cycles" => n
            .parse::<u32>()
            .ok()
            .filter(|n| (1..=1000).contains(n))
            .ok_or("expected 1..=1000 cycles"),
        _ => Err("usage: resize [--cycles N]"),
    }
}
#[test]
fn bounded_cycles() {
    assert_eq!(cycles(&[]), Ok(3));
    for n in ["0", "-1", "1001", "x"] {
        assert!(cycles(&["--cycles".into(), n.into()]).is_err());
    }
    assert_eq!(cycles(&["--cycles".into(), "30".into()]), Ok(30));
}
fn main() -> Result<(), &'static str> {
    let count = cycles(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = http::respond(stream);
        }
    });
    let mut engine = engine_servo::create();
    assert!(!engine.resize(320, 180, 1.));
    for cycle in 1..=count {
        engine.open_local(port);
        assert!(!engine.resize(0, 180, 1.));
        assert!(!engine.resize(320, 180, f32::NAN));
        for (w, h, dpi) in [(320, 180, 1.), (640, 360, 2.), (480, 270, 1.5)] {
            assert!(engine.resize(w, h, dpi));
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                engine.tick();
                if let Some(frame) = engine.take_frame() {
                    assert_eq!(frame.len(), (w * h * 4) as usize);
                    if engine.title().as_deref() == Some("Aether: Servo DOM ready")
                        && frame.as_chunks::<4>().0.contains(&[18, 24, 39, 255])
                    {
                        println!("cycle={cycle} {w}x{h} scale={dpi}");
                        break;
                    }
                }
                assert!(Instant::now() < deadline, "no painted frame");
                engine.wait(deadline.saturating_duration_since(Instant::now()));
            }
        }
        engine.close();
        engine.close();
        engine.tick();
        assert!(
            engine.events().is_empty() && engine.title().is_none() && engine.take_frame().is_none()
        );
    }
    engine.shutdown();
    println!("shutdown complete");
    Ok(())
}
