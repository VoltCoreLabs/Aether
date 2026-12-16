//! Same-origin HTTP redirect and history smoke using the real local Servo adapter.
use browser_engine::BrowserEngine;
use engine_servo::{Engine, Event};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};
use url::Url;

enum Visit {
    Navigate,
    History,
    Reload,
}

struct Fixture {
    listener: TcpListener,
    current: Option<Url>,
    redirects: usize,
    arrivals: usize,
}

impl Fixture {
    fn url(&self, path: &str) -> Url {
        format!("http://{}{path}", self.listener.local_addr().unwrap())
            .parse()
            .unwrap()
    }

    fn serve_one(&mut self) {
        let (mut client, _) = match self.listener.accept() {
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
        let (status, body) = match request.split_whitespace().nth(1) {
            Some("/") => ("200 OK", "<title>Home</title>Home"),
            Some("/go") => {
                self.redirects += 1;
                ("302 Found\r\nLocation: /destination", "")
            }
            Some("/destination") => {
                self.arrivals += 1;
                ("200 OK", "<title>Destination</title>Destination")
            }
            _ => ("404 Not Found", ""),
        };
        write!(
            client,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
             Cache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }

    fn expect(
        &mut self,
        engine: &mut Engine,
        path: &str,
        title: &str,
        history: (bool, bool),
        visit: Visit,
    ) {
        let expected = self.url(path);
        let deadline = Instant::now() + Duration::from_secs(8);
        let before = self.arrivals;
        let mut changed = false;
        let mut complete = false;
        loop {
            self.serve_one();
            engine.tick();
            let _ = engine.take_frame();
            for event in engine.events() {
                match event {
                    Event::Url(url) => {
                        assert_eq!(url.origin(), expected.origin());
                        changed = url == expected;
                        self.current = Some(url);
                    }
                    Event::Error(error) => panic!("Servo: {error}"),
                    Event::Load(_) => complete = event.wire_message() == "AETHER_LOAD=Complete",
                    _ => {}
                }
            }
            let actual = (engine.can_go_back(), engine.can_go_forward());
            // A history traversal can restore a document without another load.
            // A reload, in turn, can finish without changing the displayed URL.
            let reached = match visit {
                Visit::Navigate => changed && complete,
                Visit::History => changed,
                Visit::Reload => complete && self.arrivals > before,
            };
            if reached
                && self.current.as_ref() == Some(&expected)
                && engine.title().as_deref() == Some(title)
                && actual == history
            {
                println!(
                    "{path} {title}, back={} forward={}, arrivals={}, changed={changed} complete={complete}",
                    actual.0, actual.1, self.arrivals
                );
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "expected {path} {title}: got {:?} {:?}, history={actual:?} changed={changed} complete={complete}, arrivals={}",
                self.current,
                engine.title(),
                self.arrivals
            );
            engine.wait(remaining.min(Duration::from_millis(20)));
        }
    }
}

fn main() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let mut fixture = Fixture {
        listener,
        current: None,
        redirects: 0,
        arrivals: 0,
    };
    let mut engine = engine_servo::create();
    engine.open_local(port);
    fixture.expect(&mut engine, "/", "Home", (false, false), Visit::Navigate);

    assert!(engine.navigate(fixture.url("/go")));
    fixture.expect(
        &mut engine,
        "/destination",
        "Destination",
        (true, false),
        Visit::Navigate,
    );
    assert_eq!((fixture.redirects, fixture.arrivals), (1, 1));

    // One Back must reach Home: the 302 must not create another history entry.
    engine.go_back();
    fixture.expect(&mut engine, "/", "Home", (false, true), Visit::History);
    engine.go_forward();
    fixture.expect(
        &mut engine,
        "/destination",
        "Destination",
        (true, false),
        Visit::History,
    );

    let redirects = fixture.redirects;
    engine.reload();
    fixture.expect(
        &mut engine,
        "/destination",
        "Destination",
        (true, false),
        Visit::Reload,
    );
    assert_eq!(
        fixture.redirects, redirects,
        "reload must use the final URL"
    );
    engine.shutdown();
    println!("local redirect and history complete");
}
