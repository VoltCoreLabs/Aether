use browser_engine::BrowserEngine;
use engine_servo::{Action, Engine, Event};
use std::time::{Duration, Instant};
fn until(engine: &mut Engine, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        engine.tick();
        let _ = engine.take_frame();
        if engine.title().as_deref() == Some(expected) {
            println!("{expected}");
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("expected {expected}, got {:?}", engine.title());
}
fn until_history(engine: &mut Engine, predicate: impl Fn(&Engine) -> bool, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        engine.tick();
        let _ = engine.take_frame();
        if predicate(engine) {
            println!("history {expected}");
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("expected history state {expected}");
}
fn until_url(engine: &mut Engine, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        engine.tick();
        let _ = engine.take_frame();
        if engine
            .events()
            .into_iter()
            .any(|event| matches!(event, Event::Url(url) if url.as_str() == expected))
        {
            println!("url {expected}");
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("expected URL {expected}");
}
fn check_hidden_navigation(engine: &mut Engine, command: &str) {
    // Listen to the normal waker while the retained view is hidden.
    let deadline = Instant::now() + Duration::from_millis(350);
    loop {
        engine.tick();
        assert!(
            engine
                .events()
                .iter()
                .all(|event| !matches!(event, Event::Url(_) | Event::Load(_))),
            "hidden {command} emitted a navigation event"
        );
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return;
        }
        engine.wait(remaining);
    }
}
fn check_hidden_zoom(engine: &mut Engine, base_url: &str) {
    let target = format!("{base_url}navigation");
    assert!(engine.navigate(url::Url::parse(&target).unwrap()));
    until_url(engine, &target);
    until(engine, "zoom 100");
    // Browser chrome can have focus while the page is still visible.
    engine.focus(false);
    assert!(engine.set_page_zoom(150));
    until(engine, "zoom 150");
    assert!(
        engine
            .events()
            .iter()
            .any(|event| matches!(event, Event::PageZoom(150)))
    );

    engine.hide();
    assert!(!engine.set_page_zoom(200), "a hidden view accepted zoom");
    engine.tick();
    assert!(
        engine
            .events()
            .iter()
            .all(|event| !matches!(event, Event::PageZoom(_))),
        "hidden zoom reported a confirmation"
    );

    engine.show();
    // Have the restored document report its current value on a fresh input,
    // rather than using the cached title from before hiding.
    engine.edit_key(true);
    until(engine, "zoom check 150");
    assert!(
        engine
            .events()
            .iter()
            .all(|event| !matches!(event, Event::PageZoom(_)))
    );
    assert!(engine.set_page_zoom(100));
    until(engine, "zoom 100");
    assert!(
        engine
            .events()
            .iter()
            .any(|event| matches!(event, Event::PageZoom(100)))
    );
}
fn main() {
    use std::io::{Read, Write};
    let hidden_history_only = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--hidden-history");
    let hidden_zoom_only = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--hidden-zoom");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    let base_url = format!("http://127.0.0.1:{port}/");
    std::thread::spawn(move || {
        let body = r##"<!doctype html><style>body{margin:0;height:1000px}a{cursor:pointer}a,input{background:cyan;display:block;width:200px;height:40px}</style>
<a href="#here">link</a><input><script>
document.onmousemove=e=>{if(document.title==="ready")document.title="hover "+e.target.tagName;};
document.querySelector("a").onclick=()=>document.title="link clicked";
const field=document.querySelector("input");
field.onfocus=()=>document.title="focused";
field.oninput=()=>document.title="typed "+field.value;
onwheel=e=>document.title="Wheel: "+e.deltaY;
onscroll=()=>{if(scrollY>0)document.title="scrolled";};
if(location.pathname==="/navigation"){
  let lastZoom;
  function observeZoom(){
    const zoom=Math.round(window.devicePixelRatio*100);
    if(zoom!==lastZoom){
      document.title="zoom "+zoom;
      lastZoom=zoom;
    }
    requestAnimationFrame(observeZoom);
  }
  requestAnimationFrame(observeZoom);
}else{
  requestAnimationFrame(()=>requestAnimationFrame(()=>document.title="ready"));
}
</script>"##;
        let zoom_probe = if hidden_zoom_only {
            r#"<script>
if (location.pathname === "/navigation") {
  window.addEventListener("keydown", event => {
    if (event.key === "Enter") {
      document.title = "zoom check " + Math.round(window.devicePixelRatio * 100);
    }
  });
}
</script>"#
        } else {
            ""
        };
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}{zoom_probe}",
                body.len() + zoom_probe.len()
            )
            .unwrap();
        }
    });
    let mut engine = engine_servo::create();
    engine.open_local(port);
    engine.focus(true);
    until(&mut engine, "ready");
    if hidden_zoom_only {
        check_hidden_zoom(&mut engine, &base_url);
        engine.focus(false);
        engine.shutdown();
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.title().as_deref() != Some("hover A") && Instant::now() < deadline {
        engine.pointer(5., 5., 2., Action::Move);
        engine.tick();
        let _ = engine.take_frame();
        std::thread::sleep(Duration::from_millis(30));
    }
    until(&mut engine, "hover A");
    assert_eq!(format!("{:?}", engine.cursor()), "Some(Pointer)");
    println!("cursor Pointer");
    for (y, state) in [(5., "link clicked"), (30., "focused")] {
        for action in [Action::Move, Action::Down, Action::Up] {
            engine.pointer(10., y, 2., action);
        }
        until(&mut engine, state);
        if state == "link clicked" {
            until_url(&mut engine, &format!("{base_url}#here"));
        }
    }
    engine.text("a");
    until(&mut engine, "typed a");
    engine.pointer(20., 100., 1., Action::Wheel(-50.));
    until(&mut engine, "scrolled");
    if hidden_history_only {
        until_history(
            &mut engine,
            Engine::can_go_back,
            "back available before hide",
        );
        let _ = engine.events();
    }
    engine.hide();
    // Stale input queued behind Hide must not reach the retained DOM.
    engine.focus(true);
    engine.text("x");
    engine.pointer(20., 100., 1., Action::Wheel(-50.));
    if hidden_history_only {
        engine.go_back();
        check_hidden_navigation(&mut engine, "Back");
        engine.reload();
        check_hidden_navigation(&mut engine, "Reload");
    }
    engine.show();
    engine.text("b");
    until(&mut engine, "typed ab");
    println!("hidden view restored with DOM state");
    until_history(&mut engine, Engine::can_go_back, "back available");
    engine.go_back();
    until_url(&mut engine, &base_url);
    until_history(&mut engine, Engine::can_go_forward, "forward available");
    if hidden_history_only {
        let _ = engine.events();
        engine.hide();
        engine.go_forward();
        check_hidden_navigation(&mut engine, "Forward");
        engine.show();
        engine.tick();
        assert!(engine.can_go_forward(), "hidden Forward changed history");
        println!("hidden Back, Forward and Reload left the retained view unchanged");
    }
    engine.go_forward();
    until_url(&mut engine, &format!("{base_url}#here"));
    engine.reload();
    until(&mut engine, "ready");
    println!("reload completed");
    if hidden_history_only {
        engine.focus(false);
        engine.shutdown();
        return;
    }
    assert!(!engine.navigate(url::Url::parse("https://example.com/").unwrap()));
    let target = format!("{base_url}navigation");
    assert!(engine.navigate(url::Url::parse(&target).unwrap()));
    until_url(&mut engine, &target);
    println!("local navigation completed; remote navigation rejected");
    until(&mut engine, "zoom 100");
    assert!(engine.set_page_zoom(150));
    until(&mut engine, "zoom 150");
    assert!(engine.set_page_zoom(100));
    until(&mut engine, "zoom 100");
    engine.focus(false);
    engine.shutdown();
}
