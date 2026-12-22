mod ae01_resize;
mod ae01_resize_probe;
mod local_pages;
mod page_server;
#[cfg(feature = "split-v2")]
mod split_stream;
#[cfg(feature = "split-v2")]
mod viewport_budget;

use ae01_resize::{Output, Pixels, ResizePaint};
use browser_engine::BrowserEngine;
use engine_servo::Action;
use render_bridge::control::{Control, PAGE_SCROLL_KEYS_ARG, PAGE_SCROLL_KEYS_EVENT};
use std::{
    io::{self, Write},
    sync::mpsc,
    time::Instant,
};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--stream") {
        if std::env::args_os()
            .nth(2)
            .is_some_and(|arg| arg == "--split-v2")
        {
            run_split_stream();
        } else {
            stream();
        }
    } else {
        engine_servo::lifecycle_smoke();
        println!("Aether: Servo lifecycle smoke completed");
    }
}

#[cfg(feature = "split-v2")]
fn run_split_stream() {
    let run = viewport_budget::ViewportProfile::from_split_tail(std::env::args_os().skip(3))
        .and_then(split_stream::run);
    if let Err(error) = run {
        eprintln!("AE02 host: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(feature = "split-v2"))]
fn run_split_stream() {
    eprintln!("AE02 requires the split-v2 Cargo feature");
    std::process::exit(2);
}

fn stream() {
    let probe = ae01_resize_probe::Probe::from_test_args(PAGE_SCROLL_KEYS_ARG);
    let pages = page_server::PageServer::start(std::env::var("AETHER_THEME").ok())
        .expect("start local page server");
    let port = pages.port();

    let mut engine = engine_servo::create();
    engine.open_local(port);
    let (control_tx, control_rx) = mpsc::sync_channel(64);
    let wake = engine.notifier();
    println!("AE01");
    let _ = io::stdout().flush();
    let address = format!("AETHER_URL=http://127.0.0.1:{port}/");
    let _ = write_event(address.as_bytes());
    // The opt-in is independent of the legacy history option. Only honor
    // these keys after this exact stream has successfully advertised them.
    let page_scroll_keys = std::env::args_os()
        .skip(2)
        .any(|arg| arg == PAGE_SCROLL_KEYS_ARG)
        && write_event(PAGE_SCROLL_KEYS_EVENT.as_bytes()).is_ok();
    let mut control_reader = Some(std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(Some(control)) = Control::read(&mut input) {
            if control_tx.send(Some(control)).is_err() {
                return;
            }
            wake();
        }
        let _ = control_tx.send(None);
        wake();
    }));

    // Existing --stream callers must never receive this optional field.
    let report_history = std::env::args_os()
        .nth(2)
        .is_some_and(|arg| arg == "--history-availability");
    let mut last_history = None;
    let mut resize = ResizePaint::default();
    'session: loop {
        for _ in 0..64 {
            let control = match poll_control(&control_rx, &mut control_reader) {
                Ok(Some(control)) => control,
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => break 'session,
                Err(mpsc::TryRecvError::Empty) => break,
            };
            // Coalesce consecutive resize controls, but apply their newest
            // geometry before any following input/navigation/visibility control.
            if !matches!(&control, Control::Resize(..))
                && !resize.configure(|view| engine.resize(view.width, view.height, view.scale()))
            {
                eprintln!("AE01 resize: view refused its viewport");
                break 'session;
            }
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
                Control::PageUp | Control::PageDown => {
                    if page_scroll_keys {
                        engine.scroll_page(matches!(control, Control::PageDown));
                    }
                }
                Control::Back => engine.go_back(),
                Control::Forward => engine.go_forward(),
                Control::Reload => engine.reload(),
                Control::PageZoom(percent) => {
                    let _ = engine.set_page_zoom(percent);
                }
                Control::Navigate(value) => {
                    let accepted = url::Url::parse(&value).is_ok_and(|url| engine.navigate(url));
                    if accepted {
                        resize.note_navigation();
                    }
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
                Control::Hide => {
                    if let Err(error) = resize.set_visible(false, Instant::now()) {
                        eprintln!("AE01 resize: {error}");
                        break 'session;
                    }
                    engine.hide();
                }
                Control::Show => {
                    if let Err(error) = resize.set_visible(true, Instant::now()) {
                        eprintln!("AE01 resize: {error}");
                        break 'session;
                    }
                    engine.show();
                }
                Control::Resize(width, height, scale) => {
                    if let Err(error) = resize.request(width, height, scale) {
                        eprintln!("AE01 resize: {error}");
                        break 'session;
                    }
                }
                Control::Focus(focused) => engine.focus(focused),
            }
        }

        if !resize.configure(|view| engine.resize(view.width, view.height, view.scale())) {
            eprintln!("AE01 resize: view refused its viewport");
            break;
        }
        engine.tick();
        for event in engine.events() {
            if write_event(stream_event_message(&event).as_bytes()).is_err() {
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
        if let Err(error) = stream_frame(&engine, &mut resize, probe.as_ref()) {
            eprintln!("AE01 frame: {error}");
            break;
        }
        engine.wait(resize.wait_for_event(Instant::now()));
    }
    // Revoke the client callback before tearing down the owned WebView.
    drop(resize);
    engine.shutdown();
    pages.shutdown().expect("stop local page server");
}

fn stream_frame(
    engine: &engine_servo::Engine,
    resize: &mut ResizePaint,
    probe: Option<&ae01_resize_probe::Probe>,
) -> io::Result<()> {
    if let Some(reply) = resize.begin(Instant::now()) {
        if let Some(probe) = probe {
            probe.arm();
        }
        if !engine.request_ready_screenshot(move |value| {
            reply.complete(value.map(|image| {
                let (width, height) = image.dimensions();
                Pixels {
                    width,
                    height,
                    rgba: image.into_raw(),
                }
            }));
        }) {
            return Err(io::Error::other(
                "could not request the current resize paint",
            ));
        }
    }
    if resize.can_pump(Instant::now()) && engine.paint_pending_screenshot() {
        resize.note_ready_paint_called();
    }
    match resize
        .output(Instant::now())
        .inspect_err(|_| {
            if let Some(probe) = probe {
                probe.finish(false);
            }
        })
        .map_err(io::Error::other)?
    {
        Output::Waiting => Ok(()),
        Output::Painted(Pixels {
            width,
            height,
            rgba,
        }) => {
            if let Some(probe) = probe {
                probe.finish(true);
            }
            write_frame(width, height, &rgba)
        }
        Output::Ordinary(view) => {
            if let Some(frame) = engine.take_frame() {
                write_frame(view.width, view.height, &frame)?;
            }
            Ok(())
        }
    }
}

fn poll_control(
    rx: &mpsc::Receiver<Option<Control>>,
    reader: &mut Option<std::thread::JoinHandle<()>>,
) -> Result<Option<Control>, mpsc::TryRecvError> {
    let next = rx.try_recv();
    // Only the terminal marker or disconnect means the reader can no longer
    // block in stdin. A failed stdout write alone does not close the input.
    if matches!(next, Ok(None) | Err(mpsc::TryRecvError::Disconnected))
        && let Some(reader) = reader.take()
        && reader.join().is_err()
    {
        eprintln!("Control reader thread panicked");
    }
    next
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

fn stream_event_message(event: &engine_servo::Event) -> String {
    use engine_servo::Event;

    match event {
        Event::Title(title) => {
            bounded_display_text("AETHER_TITLE=", title.as_deref().unwrap_or(""))
        }
        Event::Error(error) => bounded_display_text("AETHER_ERROR=", error),
        // The address and machine-readable fields remain exact.
        _ => event.wire_message(),
    }
}

fn bounded_display_text(prefix: &str, body: &str) -> String {
    const ELLIPSIS: &str = "…";
    let budget = render_bridge::MAX_EVENT_BYTES - prefix.len();
    let (body, suffix) = if body.len() > budget {
        let end = body.floor_char_boundary(budget - ELLIPSIS.len());
        (&body[..end], ELLIPSIS)
    } else {
        (body, "")
    };
    let mut message = String::with_capacity(prefix.len() + body.len() + suffix.len());
    message.push_str(prefix);
    message.push_str(body);
    message.push_str(suffix);
    message
}

#[cfg(test)]
mod display_event_tests {
    use super::*;
    use engine_servo::Event;

    #[test]
    fn short_display_events_and_other_fields_preserve_the_old_bytes() {
        for event in [
            Event::Title(None),
            Event::Title(Some("О проекте — Aether".into())),
            Event::Error("Страница недоступна".into()),
            Event::Url("http://127.0.0.1:8080/about".parse().unwrap()),
            Event::PageZoom(150),
        ] {
            assert_eq!(stream_event_message(&event), event.wire_message());
        }
    }

    #[test]
    fn display_text_at_the_limit_remains_unchanged() {
        let prefix = "AETHER_TITLE=";
        let budget = render_bridge::MAX_EVENT_BYTES - prefix.len();
        let body = format!("{}я", "a".repeat(budget - 'я'.len_utf8()));
        let event = Event::Title(Some(body));
        let message = stream_event_message(&event);
        assert_eq!(message, event.wire_message());
        assert_eq!(message.len(), render_bridge::MAX_EVENT_BYTES);
        assert!(render_bridge::event_header(message.len()).is_ok());
    }

    #[test]
    fn long_display_text_keeps_utf8_and_the_suffix_inside_the_event() {
        for (prefix, event) in [
            ("AETHER_TITLE=", Event::Title as fn(Option<String>) -> Event),
            ("AETHER_ERROR=", |value| Event::Error(value.unwrap())),
        ] {
            let budget = render_bridge::MAX_EVENT_BYTES - prefix.len();
            // The last permitted body byte falls inside a multibyte character.
            let prefix_body = "a".repeat(budget - '…'.len_utf8() - 1);
            let original = format!("{prefix_body}я — Aether");
            let message = stream_event_message(&event(Some(original)));

            assert_eq!(message, format!("{prefix}{prefix_body}…"));
            assert!(render_bridge::event_header(message.len()).is_ok());
        }
    }
}

#[cfg(test)]
mod control_reader_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn only_a_terminal_control_result_consumes_the_reader() {
        let limit = Duration::from_secs(2);
        for send_eof in [true, false] {
            let (tx, rx) = mpsc::sync_channel(2);
            let (go, start) = mpsc::sync_channel(1);
            let (sent, ready) = mpsc::sync_channel(1);
            let mut reader = Some(std::thread::spawn(move || {
                start.recv_timeout(limit).unwrap();
                tx.send(Some(Control::Hide)).unwrap();
                if send_eof {
                    tx.send(None).unwrap();
                }
                drop(tx);
                sent.send(()).unwrap();
            }));

            assert_eq!(
                poll_control(&rx, &mut reader),
                Err(mpsc::TryRecvError::Empty)
            );
            assert!(reader.is_some());
            go.send(()).unwrap();
            ready.recv_timeout(limit).unwrap();
            assert_eq!(poll_control(&rx, &mut reader), Ok(Some(Control::Hide)));
            assert!(reader.is_some());
            let expected = if send_eof {
                Ok(None)
            } else {
                Err(mpsc::TryRecvError::Disconnected)
            };
            assert_eq!(poll_control(&rx, &mut reader), expected);
            assert!(reader.is_none());
        }
    }
}
