use browser_engine::BrowserEngine;
use engine_servo::Action;
use render_bridge::control::Control;
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[path = "support/http.rs"]
mod http;

use std::io::{self, Write};
fn packet(tag: u8, data: &[u8]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(&[tag])?;
    out.write_all(&(data.len() as u32).to_le_bytes())?;
    out.write_all(data)?;
    out.flush()
}
fn write_frame(out: &mut impl Write, width: u32, height: u32, frame: &[u8]) -> io::Result<()> {
    if !(1..=4096).contains(&width)
        || !(1..=4096).contains(&height)
        || frame.len() != (width * height * 4) as usize
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut header = [0; 13];
    header[0] = b'F';
    header[1..5].copy_from_slice(&(8 + frame.len() as u32).to_le_bytes());
    header[5..9].copy_from_slice(&width.to_le_bytes());
    header[9..].copy_from_slice(&height.to_le_bytes());
    out.write_all(&header)?;
    out.write_all(frame)?;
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
    let (tx, rx) = std::sync::mpsc::sync_channel(64);
    if stream {
        println!("AE01");
        packet(
            b'E',
            format!("AETHER_URL=http://127.0.0.1:{port}/").as_bytes(),
        )
        .unwrap();
        let wake = engine.notifier();
        std::thread::spawn(move || {
            let mut input = io::stdin().lock();
            while let Ok(Some(cmd)) = Control::read(&mut input) {
                if tx.send(Some(cmd)).is_err() {
                    return;
                }
                wake();
            }
            let _ = tx.send(None);
            wake();
        });
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut painted = false;
    let mut size = (320, 180);
    'session: while stream || Instant::now() < deadline {
        for _ in 0..64 {
            let Ok(cmd) = rx.try_recv() else {
                break;
            };
            match cmd {
                None => break 'session,
                Some(Control::Pointer(tag, x, y, d)) => {
                    let action = match tag {
                        b'D' => {
                            engine.focus(true);
                            Action::Down
                        }
                        b'U' => Action::Up,
                        b'W' => Action::Wheel(d.into()),
                        _ => Action::Move,
                    };
                    engine.pointer(x, y, 1., action);
                }
                Some(Control::Text(c)) => engine.text(&c.to_string()),
                Some(Control::Enter) => engine.edit_key(true),
                Some(Control::Backspace) => engine.edit_key(false),
                Some(Control::ArrowLeft) => engine.arrow_left(),
                Some(Control::ArrowRight) => engine.arrow_right(),
                // The fixture does not advertise opt-in page scrolling.
                Some(Control::PageUp | Control::PageDown) => {}
                Some(Control::Delete) => engine.delete_forward(),
                Some(Control::Resize(width, height, scale)) => {
                    if engine.resize(width, height, scale) {
                        size = (width, height);
                    }
                }
                Some(Control::Focus(focused)) => engine.focus(focused),
                Some(Control::Back) => engine.go_back(),
                Some(Control::Forward) => engine.go_forward(),
                Some(Control::Reload) => engine.reload(),
                Some(Control::PageZoom(percent)) => {
                    let _ = engine.set_page_zoom(percent);
                }
                Some(Control::Navigate(url)) => {
                    if let Ok(url) = url::Url::parse(&url)
                        && !engine.navigate(url)
                    {
                        eprintln!("fixture rejected navigation outside its local origin");
                    }
                }
                Some(Control::Hide) => engine.hide(),
                Some(Control::Show) => engine.show(),
            }
        }
        engine.tick();
        for event in engine.events() {
            if stream {
                if packet(b'E', event.wire_message().as_bytes()).is_err() {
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
            if stream && write_frame(&mut io::stdout().lock(), size.0, size.1, &frame).is_err() {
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
#[test]
fn frame_wire_format_and_bounds() {
    let mut bytes = Vec::new();
    for (w, h) in [(0, 1), (4097, 1), (1, 2)] {
        assert!(write_frame(&mut bytes, w, h, &[1, 2, 3, 4]).is_err());
    }
    assert!(bytes.is_empty());
    write_frame(&mut bytes, 1, 1, &[1, 2, 3, 4]).unwrap();
    assert_eq!(
        bytes,
        [b'F', 12, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 2, 3, 4]
    );
    let render_bridge::Packet::Frame {
        width,
        height,
        rgba,
    } = render_bridge::read_packet(&mut bytes.as_slice()).unwrap()
    else {
        panic!()
    };
    assert_eq!((width, height, rgba), (1, 1, vec![3, 2, 1, 4]));
}
