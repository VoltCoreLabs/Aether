//! Close a real Servo WebView while its local document is still loading.
use browser_engine::BrowserEngine;
use engine_servo::{Engine, Event, HistoryAvailability};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

#[path = "support/http.rs"]
mod http;

fn wait(engine: &Engine, deadline: Instant) {
    let remaining = deadline.saturating_duration_since(Instant::now());
    assert!(!remaining.is_zero(), "local WebView timed out");
    engine.wait(remaining.min(Duration::from_millis(10)));
}

fn open(engine: &mut Engine, listener: &TcpListener) -> io::Result<TcpStream> {
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port().try_into().unwrap();
    engine.open_local(port);
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        engine.tick();
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false)?;
                return Ok(socket);
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => wait(engine, deadline),
            Err(error) => return Err(error),
        }
    }
}

fn main() -> io::Result<()> {
    // Separate loopback ports make the two documents unambiguous in URL events.
    let original = TcpListener::bind("127.0.0.1:0")?;
    let replacement = TcpListener::bind("127.0.0.1:0")?;
    let expected = format!("http://{}/", replacement.local_addr()?);
    let mut engine = engine_servo::create();
    let mut pending = open(&mut engine, &original)?;
    pending.set_read_timeout(Some(Duration::from_secs(1)))?;
    pending.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut request = BufReader::new((&pending).take(8192)).lines();
    assert!(request.next().unwrap()?.starts_with("GET / HTTP/1."));
    assert!(request.map_while(Result::ok).any(|line| line.is_empty()));

    // A complete request without a response is the barrier, not a timed sleep.
    engine.close();
    assert!(engine.title().is_none());
    assert!(engine.history_availability().is_none());
    assert!(engine.events().is_empty());
    assert!(engine.take_frame().is_none());

    let fresh = open(&mut engine, &replacement)?;
    // Servo may already have cancelled the old request before this late reply.
    let body = "<title>Previous document</title>";
    if let Err(error) = write!(
        pending,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ) && !matches!(
        error.kind(),
        ErrorKind::BrokenPipe
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::NotConnected
    ) {
        return Err(error);
    }
    drop(pending);
    http::respond(fresh)?;

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut saw_url = false;
    let mut complete = false;
    let mut frame = false;
    loop {
        engine.tick();
        frame |= engine.take_frame().is_some();
        for event in engine.events() {
            match event {
                Event::Url(url) => {
                    assert!(url.as_str() == expected, "unexpected document URL");
                    saw_url = true;
                }
                Event::Title(Some(title)) => assert_ne!(title, "Previous document"),
                Event::Load(_) => complete = event.wire_message() == "AETHER_LOAD=Complete",
                Event::Error(_) => panic!("Servo reported an error"),
                _ => {}
            }
        }
        assert!(!engine.can_go_back() && !engine.can_go_forward());
        if saw_url
            && complete
            && frame
            && engine.title().as_deref() == Some("Aether: Servo DOM ready")
            && engine.history_availability()
                == Some(HistoryAvailability {
                    back: false,
                    forward: false,
                })
        {
            break;
        }
        wait(&engine, deadline);
    }
    engine.shutdown();
    println!("Closed during load; replacement URL, title, frame and history passed");
    Ok(())
}
