use browser_engine::BrowserEngine;
use engine_servo::{Engine, Event};
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[path = "../examples/support/http.rs"]
mod http;

fn wait_for(engine: &mut Engine, condition: impl Fn(&Engine) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        engine.tick();
        if condition(engine) {
            return;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out: {:?}", engine.title());
        engine.wait(remaining.min(Duration::from_millis(50)));
    }
}

#[test]
fn hiding_defers_readback_and_restores_the_resized_surface() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let server = std::thread::spawn(move || http::respond(listener.accept().unwrap().0).unwrap());

    let mut engine = engine_servo::create();
    engine.open_local(port);
    // Leave the initial frame pending, like a Hide arriving before the next paint.
    wait_for(&mut engine, |e| {
        e.title().as_deref() == Some("Aether: Servo DOM ready")
    });
    server.join().unwrap();
    engine.hide();
    assert!(engine.take_frame().is_none(), "read back a hidden surface");
    assert!(
        engine.cursor().is_none(),
        "cursor leaked from a hidden view"
    );

    let events = engine.events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Title(Some(title)) if title == "Aether: Servo DOM ready"))
    );
    assert!(!events.iter().any(|e| matches!(e, Event::Cursor(_))));
    // Moving focus to browser chrome does not make the page invisible.
    engine.show();
    engine.focus(false);
    wait_for(&mut engine, |e| e.take_frame().is_some());

    for (width, height, scale) in [(640, 360, 2.), (480, 270, 1.5), (320, 180, 1.)] {
        engine.hide();
        assert!(engine.resize(width, height, scale));
        engine.tick();
        assert!(
            engine.take_frame().is_none(),
            "hidden resize produced a frame"
        );
        engine.show();
        wait_for(&mut engine, |e| {
            e.take_frame().is_some_and(|frame| {
                assert_eq!(frame.len(), (width * height * 4) as usize);
                frame.as_chunks::<4>().0.contains(&[18, 24, 39, 255])
            })
        });
        assert!(engine.cursor().is_some());
    }
    engine.shutdown();
}
