#![cfg(feature = "local-views")]

use browser_engine::BrowserEngine;
use engine_servo::Event;
use engine_servo::local_views::{LocalViewPair, Slot};
use std::io::ErrorKind;
use std::net::TcpListener;
use std::time::{Duration, Instant};
use url::Url;

#[path = "../../../examples/support/http.rs"]
mod http;

#[derive(Clone, Copy)]
enum Evidence<'a> {
    InitialDocument,
    Url(&'a Url),
    FlagsOnly,
}

fn wait_for(
    pair: &mut LocalViewPair,
    listener: &TcpListener,
    phase: &str,
    expected: (bool, bool),
    evidence: Evidence<'_>,
) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut matched_url = !matches!(evidence, Evidence::Url(_));
    loop {
        match listener.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                http::respond(socket).unwrap();
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("local fixture: {error}"),
        }
        let parked = pair.tick().expect("selected software surface");
        for event in parked {
            if let Event::Error(error) = event {
                panic!("parked Servo view: {error}");
            }
        }
        let active = pair.active();
        for event in active.events() {
            match event {
                Event::Url(url) if matches!(evidence, Evidence::Url(target) if &url == target) => {
                    matched_url = true;
                }
                Event::Error(error) => panic!("active Servo view: {error}"),
                _ => {}
            }
        }
        let _ = active.take_frame();
        let actual = (active.can_go_back(), active.can_go_forward());
        let ready = !matches!(evidence, Evidence::InitialDocument)
            || active.title().as_deref() == Some("Aether: Servo DOM ready");
        if matched_url && ready && actual == expected {
            println!(
                "{phase}: {:?} back={}, forward={}",
                pair.selected(),
                actual.0,
                actual.1
            );
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "{phase}: history flags {actual:?}, expected {expected:?}; matched URL: {matched_url}"
        );
        active.wait(remaining.min(Duration::from_millis(20)));
    }
}

#[test]
fn two_local_views_keep_their_own_history() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let root = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let fragment = root.join("#more").unwrap();
    let mut pair = LocalViewPair::open(port).unwrap();

    assert_eq!(pair.selected(), Slot::First);
    wait_for(
        &mut pair,
        &listener,
        "first opens",
        (false, false),
        Evidence::InitialDocument,
    );
    assert!(pair.active().navigate(fragment.clone()));
    wait_for(
        &mut pair,
        &listener,
        "first follows fragment",
        (true, false),
        Evidence::Url(&fragment),
    );

    pair.select(Slot::Second).unwrap();
    wait_for(
        &mut pair,
        &listener,
        "second opens",
        (false, false),
        Evidence::InitialDocument,
    );
    assert!(pair.active().navigate(fragment.clone()));
    wait_for(
        &mut pair,
        &listener,
        "second follows fragment",
        (true, false),
        Evidence::Url(&fragment),
    );
    pair.active().go_back();
    wait_for(
        &mut pair,
        &listener,
        "second goes back",
        (false, true),
        Evidence::Url(&root),
    );

    pair.select(Slot::First).unwrap();
    wait_for(
        &mut pair,
        &listener,
        "first retains its fragment history",
        (true, false),
        Evidence::FlagsOnly,
    );
    pair.active().go_back();
    wait_for(
        &mut pair,
        &listener,
        "first goes back",
        (false, true),
        Evidence::Url(&root),
    );
    pair.active().go_forward();
    wait_for(
        &mut pair,
        &listener,
        "first goes forward",
        (true, false),
        Evidence::Url(&fragment),
    );

    pair.select(Slot::Second).unwrap();
    wait_for(
        &mut pair,
        &listener,
        "second retains forward history",
        (false, true),
        Evidence::FlagsOnly,
    );
    pair.shutdown();
}
