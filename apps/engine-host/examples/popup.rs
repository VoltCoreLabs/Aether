//! Verify that unsupported auxiliary views are denied without losing the parent.
use browser_engine::BrowserEngine;
use engine_servo::{Action, Engine, Event};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

const PAGE: &str = r##"<!doctype html>
<style>
body { margin: 0 }
button, a, input { display: block; box-sizing: border-box; margin: 0; width: 200px; height: 40px }
</style>
<button id="open">Open a new window</button>
<a href="#other" target="_blank">Open a new tab</a>
<input aria-label="Parent field">
<script>
document.querySelector("button").onclick = () => {
    const child = window.open("#popup", "aether-popup");
    document.title = child === null ? "denied" : "unexpected child";
};
document.querySelector("a").onclick = () => document.title = "link clicked";
const field = document.querySelector("input");
field.onfocus = () => document.title = "focused";
field.oninput = () => document.title = "typed " + field.value;
requestAnimationFrame(() => requestAnimationFrame(() => document.title = "ready"));
</script>"##;

fn wait_for(engine: &mut Engine, parent: &str, expected: &str, blocked: u32) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        engine.tick();
        let _ = engine.take_frame();
        for event in engine.events() {
            match event {
                Event::Error(reason) => panic!("engine error: {reason}"),
                Event::Url(url) => assert_eq!(url.as_str(), parent),
                _ => {}
            }
        }
        let count = engine.blocked_popup_count();
        assert!(count <= blocked, "unexpected extra popup request");
        if engine.title().as_deref() == Some(expected) && count == blocked {
            assert!(!engine.can_go_back() && !engine.can_go_forward());
            println!("{expected}: {count} blocked");
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "waiting for {expected}, got {:?} and {count} denials",
            engine.title()
        );
        engine.wait(remaining.min(Duration::from_millis(50)));
    }
}

fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let parent = format!("http://127.0.0.1:{port}/");
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut lines = BufReader::new((&client).take(8192)).lines();
        assert!(lines.next().unwrap().unwrap().starts_with("GET / HTTP/1."));
        assert!(lines.any(|line| line.unwrap().is_empty()));
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
            PAGE.len()
        )
        .unwrap();
    });

    let mut engine = engine_servo::create();
    engine.open_local(port);
    engine.focus(true);
    wait_for(&mut engine, &parent, "ready", 0);
    server.join().unwrap();

    for (y, expected, blocked) in [
        (20., "denied", 1),
        (60., "link clicked", 2),
        (100., "focused", 2),
    ] {
        for action in [Action::Move, Action::Down, Action::Up] {
            engine.pointer(20., y, 1., action);
        }
        wait_for(&mut engine, &parent, expected, blocked);
    }
    engine.text("x");
    wait_for(&mut engine, &parent, "typed x", 2);
    engine.close();
    assert_eq!(engine.blocked_popup_count(), 0);
    engine.shutdown();
}
