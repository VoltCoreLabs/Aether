//! Exercise the real session worker without opening a window or launching Servo.
#[path = "../src/engine_session.rs"]
mod engine_session;

use async_channel::{Receiver, TryRecvError};
use engine_session::{EngineSession, ReaderCompletion, StopReceipt};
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
    let Some(Control::Text(marker @ ('A' | 'B' | 'C' | 'D'))) = Control::read(&mut input).unwrap()
    else {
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
    if marker == 'D' {
        // Finish normally even when the owner hasn't consumed the final events.
        send_event(&mut output, "AETHER_TITLE=final-1");
        send_event(&mut output, "AETHER_TITLE=final-2");
    }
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

fn assert_child_reaped(stopped: &Receiver<StopReceipt>) {
    assert!(matches!(next(stopped), Some(StopReceipt::Reaped)));
    assert!(next(stopped).is_none());
}

fn observed(executable: std::path::PathBuf) -> (EngineSession, Receiver<ReaderCompletion>) {
    let (tx, rx) = async_channel::bounded(1);
    (
        EngineSession::spawn_with_reader_completion(executable, Some(tx)),
        rx,
    )
}

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--stream")
    {
        return fixture();
    }

    let executable = std::env::current_exe().unwrap();
    let (session, completion) = observed(executable.clone());
    session.commands.try_send(Control::Text('C')).unwrap();
    assert!(matches!(
        next(&session.packets),
        Some(Packet::Event(event)) if event == "AETHER_TITLE=C"
    ));
    // The owner no longer needs pixels, but the same child still closes normally.
    drop(session.packets);
    drop(session.commands);
    assert_child_reaped(&session.stopped);
    assert!(matches!(next(&completion), Some(ReaderCompletion::Stopped)));
    assert!(next(&completion).is_none());

    let (session, completion) = observed(executable.clone());
    session.commands.try_send(Control::Text('D')).unwrap();
    assert!(matches!(
        next(&session.packets),
        Some(Packet::Event(event)) if event == "AETHER_TITLE=D"
    ));
    drop(session.commands);
    assert_child_reaped(&session.stopped);
    // Keep the receiver alive but paused until the bounded reader receipt.
    assert!(matches!(
        next(&completion),
        Some(ReaderCompletion::Unconfirmed)
    ));
    assert!(next(&completion).is_none());
    for expected in [
        "AETHER_TITLE=final-1",
        "AETHER_TITLE=final-2",
        "AETHER_TITLE=EOF",
    ] {
        assert!(matches!(
            next(&session.packets),
            Some(Packet::Event(event)) if event == expected
        ));
    }
    assert!(next(&session.packets).is_none());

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
        assert_child_reaped(&session.stopped);
    }
    println!("Unexpected child exit and fresh session shutdown passed");
    ExitCode::SUCCESS
}
