//! Exercise the built-in page icon through Servo's decoded WebView metadata.
use browser_engine::BrowserEngine;
use engine_servo::{Engine, Event};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[path = "../src/local_pages.rs"]
mod local_pages;

const AETHER_ICON: Option<(u32, u32)> = Some((128, 128));

fn serve_one(listener: &TcpListener) {
    let (mut client, _) = match listener.accept() {
        Ok(connection) => connection,
        Err(error) if error.kind() == ErrorKind::WouldBlock => return,
        Err(error) => panic!("fixture: {error}"),
    };
    client.set_nonblocking(false).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut lines = BufReader::new((&client).take(8192)).lines();
    let request = lines.next().unwrap().unwrap();
    assert!(lines.any(|line| line.unwrap().is_empty()));
    let path = request.split_whitespace().nth(1).unwrap();
    if path == "/plain" {
        // This document exists only in the example, not in the host's route table.
        let body = "<!doctype html><title>Plain</title>Plain";
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    } else {
        local_pages::respond(&mut client, path, None).unwrap();
    }
}

fn expect(
    engine: &mut Engine,
    listener: &TcpListener,
    path: &str,
    title: &str,
    icon: Option<(u32, u32)>,
) {
    let expected = format!("http://{}{path}", listener.local_addr().unwrap());
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut current = None;
    loop {
        serve_one(listener);
        engine.tick();
        let _ = engine.take_frame();
        for event in engine.events() {
            match event {
                Event::Url(url) => current = Some(url),
                Event::Error(error) => panic!("Servo: {error}"),
                _ => {}
            }
        }
        if current.as_ref().is_some_and(|url| url.as_str() == expected)
            && engine.title().as_deref() == Some(title)
            && engine.favicon_size() == icon
        {
            println!("{path} {title} favicon={icon:?}");
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "expected {path} {title} {icon:?}, got {current:?} {:?} {:?}",
            engine.title(),
            engine.favicon_size()
        );
        engine.wait(remaining.min(Duration::from_millis(20)));
    }
}

fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let mut engine = engine_servo::create();
    assert_eq!(engine.favicon_size(), None);
    engine.open_local(address.port().try_into().unwrap());
    expect(&mut engine, &listener, "/", "Aether", AETHER_ICON);
    assert!(engine.navigate(format!("http://{address}/plain").parse().unwrap()));
    expect(&mut engine, &listener, "/plain", "Plain", None);
    engine.go_back();
    expect(&mut engine, &listener, "/", "Aether", AETHER_ICON);
    assert!(engine.navigate(format!("http://{address}/about").parse().unwrap()));
    expect(
        &mut engine,
        &listener,
        "/about",
        "О проекте — Aether",
        AETHER_ICON,
    );
    engine.close();
    assert_eq!(engine.favicon_size(), None);
    engine.shutdown();
    println!("favicon cleared on close");
}
