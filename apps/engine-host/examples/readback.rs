#[test]
fn nearest_rank_and_bandwidth() {
    let samples: Vec<_> = (1..=20).rev().collect();
    assert_eq!(percentile(&samples, 50), 10);
    assert_eq!(percentile(&samples, 95), 19);
    assert_eq!(mbps(1_000_000, &[1000, 1000]), 1000.);
}
use browser_engine::BrowserEngine;
use std::time::{Duration, Instant};
#[path = "support/http.rs"]
mod http;

fn percentile(samples: &[u128], pct: usize) -> u128 {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    sorted[(sorted.len() * pct).div_ceil(100) - 1]
}

// Decimal MB/s: bytes divided by microseconds.
fn mbps(bytes: usize, samples: &[u128]) -> f64 {
    bytes as f64 * samples.len() as f64 / samples.iter().sum::<u128>() as f64
}

fn main() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = http::respond(stream);
        }
    });
    let mut engine = engine_servo::create();
    engine.open_local(port);
    println!("width,height,n,p50_us,p95_us,MB_s");
    for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440)] {
        assert!(engine.resize(w, h, 1.));
        let bytes = (w * h * 4) as usize;
        let mut samples = Vec::new();
        let mut warmup = 3;
        let deadline = Instant::now() + Duration::from_secs(45);
        while samples.len() < 20 {
            assert!(Instant::now() < deadline, "frame timeout at {w}x{h}");
            engine.tick();
            let start = Instant::now();
            if let Some(frame) = engine.take_frame() {
                let us = start.elapsed().as_micros();
                assert_eq!(frame.len(), bytes);
                if engine.title().as_deref() == Some("Aether: Servo DOM ready")
                    && frame.as_chunks::<4>().0.contains(&[18, 24, 39, 255])
                {
                    if warmup > 0 {
                        warmup -= 1;
                    } else {
                        samples.push(us);
                    }
                }
            } else {
                engine.wait(deadline.saturating_duration_since(Instant::now()));
            }
        }
        println!(
            "{w},{h},{},{},{},{:.1}",
            samples.len(),
            percentile(&samples, 50),
            percentile(&samples, 95),
            mbps(bytes, &samples)
        );
    }
    engine.shutdown();
}
