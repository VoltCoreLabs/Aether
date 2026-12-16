#[test]
fn nearest_rank_and_bandwidth() {
    let samples: Vec<_> = (1..=20).rev().collect();
    assert_eq!(percentiles(&samples), [10, 19, 20]);
    assert_eq!(mbps(1_000_000, &[1000, 1000]), 1000.);
}

#[test]
fn input_latency_requires_the_changed_pixel_in_a_returned_frame() {
    let old = [18, 24, 39, 255];
    let changed = [0, 170, 255, 255];
    let frame = [old, old, changed].concat();
    assert!(contains_rgba(&frame, changed));
    assert!(!contains_rgba(&frame[..8], changed));
}

#[test]
fn input_latency_batch_returns_fixture_to_its_baseline_state() {
    assert_eq!(INPUT_SAMPLES % 3, 0);
    assert_eq!(input_color(0), [16, 204, 85, 255]);
    assert_eq!(input_color(1), [0, 170, 255, 255]);
    assert_eq!(input_color(2), [18, 24, 39, 255]);
}

#[test]
fn quick_and_p99_can_be_selected_independently() {
    assert_eq!(Options::parse(["--quick"]).unwrap().sizes(), &[(1280, 720)]);
    assert_eq!(Options::parse(["--p99"]).unwrap().sizes(), ALL_SIZES);
    for args in [["--quick", "--p99"], ["--p99", "--quick"]] {
        let options = Options::parse(args).unwrap();
        assert_eq!(options.sizes(), QUICK_SIZES);
        assert!(options.p99);
    }
    for args in [
        ["--quick", "--invalid"],
        ["--quick", "--quick"],
        ["--p99", "--p99"],
    ] {
        assert!(Options::parse(args).is_err());
    }
}

#[test]
fn p99_appends_separate_nearest_ranks_without_changing_existing_csv() {
    // At 100 samples nearest-rank p99 is no longer the maximum.
    let frames: Vec<_> = (1..=100).rev().collect();
    let inputs: Vec<_> = (101..=200).rev().collect();
    let header = "width,height,n,p50_us,p95_us,MB_s,input_p50_us,input_p95_us";
    let row = "101,10,100,50,95,80.0,150,195";
    for args in [&[][..], &["--quick"][..]] {
        let options = Options::parse(args).unwrap();
        assert_eq!(options.header(), header);
        assert_eq!(options.row(101, 10, &frames, &inputs), row);
    }
    let extended = Options::parse(["--p99"]).unwrap();
    assert_eq!(extended.header(), format!("{header},p99_us,input_p99_us"));
    assert_eq!(
        extended.row(101, 10, &frames, &inputs),
        format!("{row},99,199")
    );
}

use browser_engine::BrowserEngine;
use engine_servo::{Action, Engine};
use std::time::{Duration, Instant};
#[path = "support/http.rs"]
mod http;

const ALL_SIZES: &[(u32, u32)] = &[(1280, 720), (1920, 1080), (2560, 1440)];
const QUICK_SIZES: &[(u32, u32)] = &[(1280, 720)];
const INPUT_SAMPLES: usize = 30;

fn input_color(sample: usize) -> [u8; 4] {
    match sample % 3 {
        0 => [16, 204, 85, 255],
        1 => [0, 170, 255, 255],
        _ => [18, 24, 39, 255],
    }
}

#[derive(Default)]
struct Options {
    quick: bool,
    p99: bool,
}

impl Options {
    fn parse(args: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self, ()> {
        let mut options = Self::default();
        for arg in args {
            match arg.as_ref() {
                "--quick" if !options.quick => options.quick = true,
                "--p99" if !options.p99 => options.p99 = true,
                _ => return Err(()),
            }
        }
        Ok(options)
    }

    fn sizes(&self) -> &'static [(u32, u32)] {
        if self.quick { QUICK_SIZES } else { ALL_SIZES }
    }

    fn header(&self) -> String {
        let base = "width,height,n,p50_us,p95_us,MB_s,input_p50_us,input_p95_us";
        if self.p99 {
            format!("{base},p99_us,input_p99_us")
        } else {
            base.to_owned()
        }
    }

    fn row(&self, w: u32, h: u32, frames: &[u128], inputs: &[u128]) -> String {
        let [p50, p95, p99] = percentiles(frames);
        let [input_p50, input_p95, input_p99] = percentiles(inputs);
        let base = format!(
            "{w},{h},{},{p50},{p95},{:.1},{input_p50},{input_p95}",
            frames.len(),
            mbps((w * h * 4) as usize, frames),
        );
        if self.p99 {
            format!("{base},{p99},{input_p99}")
        } else {
            base
        }
    }
}

fn percentiles(samples: &[u128]) -> [u128; 3] {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    [50, 95, 99].map(|pct| sorted[(sorted.len() * pct).div_ceil(100) - 1])
}

// Decimal MB/s: bytes divided by microseconds.
fn mbps(bytes: usize, samples: &[u128]) -> f64 {
    bytes as f64 * samples.len() as f64 / samples.iter().sum::<u128>() as f64
}

fn contains_rgba(frame: &[u8], color: [u8; 4]) -> bool {
    frame.as_chunks::<4>().0.contains(&color)
}

fn input_to_frame_us(engine: &mut Engine, width: u32, height: u32, color: [u8; 4]) -> u128 {
    engine.focus(true);
    let x = width as f32 - 0.5;
    let y = height as f32 - 0.5;
    engine.pointer(x, y, 1., Action::Move);
    let start = Instant::now();
    engine.pointer(x, y, 1., Action::Down);
    engine.pointer(x, y, 1., Action::Up);
    let deadline = start + Duration::from_secs(5);
    while Instant::now() < deadline {
        engine.tick();
        if let Some(frame) = engine.take_frame()
            && contains_rgba(&frame, color)
        {
            return start.elapsed().as_micros();
        }
        engine.wait(Duration::from_millis(10));
    }
    panic!("input did not produce the expected frame at {width}x{height}");
}

fn main() {
    let options = Options::parse(std::env::args().skip(1))
        .unwrap_or_else(|()| panic!("usage: readback [--quick] [--p99]"));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = http::respond(stream);
        }
    });
    let mut engine = engine_servo::create();
    engine.open_local(port);
    // This latency is synthetic input to a CPU-readable Servo frame, not display latency.
    println!("{}", options.header());
    for &(w, h) in options.sizes() {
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
        let mut input_samples = Vec::with_capacity(INPUT_SAMPLES);
        for sample in 0..INPUT_SAMPLES {
            input_samples.push(input_to_frame_us(&mut engine, w, h, input_color(sample)));
        }
        println!("{}", options.row(w, h, &samples, &input_samples));
    }
    engine.shutdown();
}
