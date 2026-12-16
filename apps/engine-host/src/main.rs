mod local_pages;

use browser_engine::BrowserEngine;
use engine_servo::Action;
use render_bridge::control::Control;
use std::{
    io::{self, Read, Write},
    net::TcpListener,
    sync::mpsc,
    time::Duration,
};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--stream") {
        stream();
    } else {
        engine_servo::lifecycle_smoke();
        println!("Aether: Servo lifecycle smoke completed");
    }
}

fn stream() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local start page");
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let theme = std::env::var("AETHER_THEME").ok();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 8192];
            let count = stream.read(&mut request).unwrap_or(0);
            let path = std::str::from_utf8(&request[..count])
                .ok()
                .and_then(|request| request.split_whitespace().nth(1))
                .unwrap_or("/");
            let _ = local_pages::respond(&mut stream, path, theme.as_deref());
        }
    });

    let mut engine = engine_servo::create();
    engine.open_local(port);
    let (control_tx, control_rx) = mpsc::sync_channel(64);
    let wake = engine.notifier();
    println!("AE01");
    let _ = io::stdout().flush();
    let address = format!("AETHER_URL=http://127.0.0.1:{port}/");
    let _ = write_event(address.as_bytes());
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(Some(control)) = Control::read(&mut input) {
            if control_tx.send(Some(control)).is_err() {
                return;
            }
            wake();
        }
        let _ = control_tx.send(None);
        wake();
    });

    // Existing --stream callers must never receive this optional field.
    let report_history = std::env::args_os()
        .nth(2)
        .is_some_and(|arg| arg == "--history-availability");
    let mut last_history = None;
    let mut size = (320, 180);
    'session: loop {
        for _ in 0..64 {
            let control = match control_rx.try_recv() {
                Ok(Some(control)) => control,
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => break 'session,
                Err(mpsc::TryRecvError::Empty) => break,
            };
            match control {
                Control::Pointer(tag, x, y, delta) => {
                    let action = match tag {
                        b'D' => {
                            engine.focus(true);
                            Action::Down
                        }
                        b'U' => Action::Up,
                        b'W' => Action::Wheel(delta.into()),
                        _ => Action::Move,
                    };
                    engine.pointer(x, y, 1., action);
                }
                Control::Text(character) => engine.text(&character.to_string()),
                Control::Enter => engine.edit_key(true),
                Control::Backspace => engine.edit_key(false),
                Control::ArrowLeft => engine.arrow_left(),
                Control::ArrowRight => engine.arrow_right(),
                Control::Delete => engine.delete_forward(),
                Control::Back => engine.go_back(),
                Control::Forward => engine.go_forward(),
                Control::Reload => engine.reload(),
                Control::PageZoom(percent) => {
                    let _ = engine.set_page_zoom(percent);
                }
                Control::Navigate(value) => {
                    let accepted = url::Url::parse(&value).is_ok_and(|url| engine.navigate(url));
                    if !accepted
                        && write_event(
                            "AETHER_ERROR=Доступны только страницы локального сервера Aether"
                                .as_bytes(),
                        )
                        .is_err()
                    {
                        break 'session;
                    }
                }
                Control::Hide => engine.hide(),
                Control::Show => engine.show(),
                Control::Resize(width, height, scale) => {
                    if engine.resize(width, height, scale) {
                        size = (width, height);
                    }
                }
                Control::Focus(focused) => engine.focus(focused),
            }
        }

        engine.tick();
        for event in engine.events() {
            if write_event(event.wire_message().as_bytes()).is_err() {
                break 'session;
            }
        }
        if report_history {
            let history = engine.history_availability();
            if history != last_history {
                last_history = history;
                let message: &[u8] = match history.map(|value| (value.back, value.forward)) {
                    Some((false, false)) => b"AETHER_HISTORY=00",
                    Some((true, false)) => b"AETHER_HISTORY=10",
                    Some((false, true)) => b"AETHER_HISTORY=01",
                    Some((true, true)) => b"AETHER_HISTORY=11",
                    None => b"AETHER_HISTORY=?",
                };
                if write_event(message).is_err() {
                    break 'session;
                }
            }
        }
        if let Some(frame) = engine.take_frame()
            && write_frame(size.0, size.1, &frame).is_err()
        {
            break;
        }
        if !engine.wait(Duration::from_secs(60)) {
            continue;
        }
    }
    engine.shutdown();
}

fn write_event(payload: &[u8]) -> io::Result<()> {
    let header = render_bridge::event_header(payload.len())?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(&header)?;
    stdout.write_all(payload)?;
    stdout.flush()
}

fn write_frame(width: u32, height: u32, rgba: &[u8]) -> io::Result<()> {
    let header = render_bridge::frame_header(width, height, rgba.len())?;
    let mut stdout = io::stdout().lock();
    stdout.write_all(&header)?;
    stdout.write_all(rgba)?;
    stdout.flush()
}
