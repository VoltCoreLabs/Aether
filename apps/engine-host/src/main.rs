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
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 8192];
            let count = stream.read(&mut request).unwrap_or(0);
            let path = std::str::from_utf8(&request[..count])
                .ok()
                .and_then(|request| request.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, body) = match path {
                "/" => ("200 OK", START_PAGE),
                "/about" => ("200 OK", ABOUT_PAGE),
                _ => ("404 Not Found", NOT_FOUND_PAGE),
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });

    let mut engine = engine_servo::create();
    engine.open_local(port);
    let (control_tx, control_rx) = mpsc::sync_channel(64);
    let wake = engine.notifier();
    println!("AE01");
    let _ = io::stdout().flush();
    let address = format!("AETHER_URL=http://127.0.0.1:{port}/");
    let _ = write_packet(b'E', address.as_bytes());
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
                Control::Back => engine.go_back(),
                Control::Forward => engine.go_forward(),
                Control::Reload => engine.reload(),
                Control::PageZoom(percent) => {
                    let _ = engine.set_page_zoom(percent);
                }
                Control::Navigate(value) => {
                    let accepted = url::Url::parse(&value).is_ok_and(|url| engine.navigate(url));
                    if !accepted
                        && write_packet(
                            b'E',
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
            if write_packet(b'E', event.wire_message().as_bytes()).is_err() {
                break 'session;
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

fn write_packet(tag: u8, payload: &[u8]) -> io::Result<()> {
    if payload.len() > 4096 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(&[tag])?;
    stdout.write_all(&(payload.len() as u32).to_le_bytes())?;
    stdout.write_all(payload)?;
    stdout.flush()
}

fn write_frame(width: u32, height: u32, rgba: &[u8]) -> io::Result<()> {
    if !(1..=4096).contains(&width)
        || !(1..=4096).contains(&height)
        || rgba.len() != (width * height * 4) as usize
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut header = [0; 13];
    header[0] = b'F';
    header[1..5].copy_from_slice(&(8 + rgba.len() as u32).to_le_bytes());
    header[5..9].copy_from_slice(&width.to_le_bytes());
    header[9..].copy_from_slice(&height.to_le_bytes());
    let mut stdout = io::stdout().lock();
    stdout.write_all(&header)?;
    stdout.write_all(rgba)?;
    stdout.flush()
}

const START_PAGE: &str = r#"<!doctype html>
<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>Aether</title>
<style>
body{margin:0;padding:48px;font:16px system-ui;background:#121827;color:#e8eaf4}
main{max-width:760px;margin:auto}h1{font-size:48px;margin:0 0 8px}p{color:#b7bfd3;line-height:1.6}
a{color:#a990ff}.card{padding:24px;margin-top:24px;border:1px solid #34354c;border-radius:16px;background:#1a1b2e}
</style>
<main><h1>Aether</h1><p>Браузер на Rust с GPUI и Servo.</p>
<section class="card"><strong>Servo запущен</strong><p>Прокрутка, мышь и клавиатура передаются веб-странице.</p>
<a href="/about">О проекте</a></section></main>"#;

const ABOUT_PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>О проекте — Aether</title>
<style>body{margin:48px;font:16px system-ui;background:#121827;color:#e8eaf4}a{color:#a990ff}</style>
<h1>О проекте Aether</h1><p>Эта локальная страница проверяет навигацию Servo.</p><a href="/">На главную</a>"#;

const NOT_FOUND_PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>Страница не найдена</title>
<style>body{margin:48px;font:16px system-ui;background:#121827;color:#e8eaf4}</style>
<h1>Страница не найдена</h1><a href="/">На главную</a>"#;
