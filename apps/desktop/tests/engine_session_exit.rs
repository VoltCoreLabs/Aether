//! Exercise the real session worker without opening a window or launching Servo.
#[path = "../src/engine_session.rs"]
mod engine_session;

use async_channel::{Receiver, TryRecvError};
use engine_session::{EngineSession, StopReceipt};
use render_bridge::{Packet, control::Control};
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

fn send_event(output: &mut impl Write, event: &str) {
    output
        .write_all(&render_bridge::event_header(event.len()).unwrap())
        .unwrap();
    output.write_all(event.as_bytes()).unwrap();
    output.flush().unwrap();
}

// Only this integration test binary is used as the deterministic child.
fn fixture() -> ExitCode {
    let mut input = io::stdin().lock();
    let Some(Control::Text(marker @ ('A' | 'B'))) = Control::read(&mut input).unwrap() else {
        panic!("missing session marker");
    };
    let mut output = io::stdout().lock();
    output.write_all(b"AE01\n").unwrap();
    send_event(&mut output, &format!("AETHER_TITLE={marker}"));

    if marker == 'A' {
        // Finish without waiting for the owner to close the command pipe.
        return ExitCode::from(23);
    }
    assert!(Control::read(&mut input).unwrap().is_none());
    send_event(&mut output, "AETHER_TITLE=EOF");
    ExitCode::SUCCESS
}

fn next<T>(queue: &Receiver<T>) -> Option<T> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match queue.try_recv() {
            Ok(value) => return Some(value),
            Err(TryRecvError::Closed) => return None,
            Err(TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "session channel timeout");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--stream")
    {
        return fixture();
    }

    let executable = std::env::current_exe().unwrap();
    for marker in ['A', 'B'] {
        let session = EngineSession::spawn(executable.clone());
        session.commands.try_send(Control::Text(marker)).unwrap();
        assert!(matches!(
            next(&session.packets),
            Some(Packet::Event(event)) if event == format!("AETHER_TITLE={marker}")
        ));
        if marker == 'A' {
            // The desktop retires the route on packet EOF, then drops its sender.
            assert!(next(&session.packets).is_none());
        }
        drop(session.commands);
        if marker == 'B' {
            assert!(
                matches!(next(&session.packets), Some(Packet::Event(event)) if event == "AETHER_TITLE=EOF")
            );
            assert!(next(&session.packets).is_none());
        }
        assert!(matches!(next(&session.stopped), Some(StopReceipt::Reaped)));
        assert!(next(&session.stopped).is_none());
    }
    println!("Unexpected child exit and fresh session shutdown passed");
    ExitCode::SUCCESS
}
