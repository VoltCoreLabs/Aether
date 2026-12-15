use browser_engine::BrowserEngine;
use engine_servo::{Action, Engine};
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
fn main() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().try_into().unwrap();
    std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0; 4096];
        let _ = s.read(&mut buf).unwrap();
        let body = r##"<!doctype html><style>body{margin:0;height:1000px}a{cursor:pointer}a,input{background:cyan;display:block;width:200px;height:40px}</style>
<a href="#here">link</a><input><script>
document.onmousemove=e=>{if(document.title==="ready")document.title="hover "+e.target.tagName;};
document.querySelector("a").onclick=()=>document.title="link clicked";
const field=document.querySelector("input");
field.onfocus=()=>document.title="focused";
field.oninput=()=>document.title="typed "+field.value;
onwheel=e=>document.title="Wheel: "+e.deltaY;
onscroll=()=>{if(scrollY>0)document.title="scrolled";};
requestAnimationFrame(()=>requestAnimationFrame(()=>document.title="ready"));
</script>"##;
        write!(s,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
    });
    let mut engine = engine_servo::create();
    engine.open_local(port);
    engine.focus(true);
    until(&mut engine, "ready");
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
    }
    engine.text("a");
    until(&mut engine, "typed a");
    engine.pointer(20., 100., 1., Action::Wheel(-50.));
    until(&mut engine, "scrolled");
    engine.hide();
    engine.show();
    engine.text("b");
    until(&mut engine, "typed ab");
    println!("hidden view restored with DOM state");
    engine.focus(false);
    engine.shutdown();
}
