//! One initial load per fresh WebView. This checks native callback routing,
//! not permission to fetch, authenticated IPC, repeated navigation or a commit.
use std::cell::{Cell, RefCell};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpListener};
use std::rc::Rc;
use std::time::{Duration, Instant};

use servo::{
    LoadStatus, Opts, RenderingContext, Servo, ServoBuilder, ServoDelegate,
    SoftwareRenderingContext, WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder,
    WebViewDelegate, WebViewId,
};
use url::Url;

const B_TITLE: &str = "Owned document B";
const B_BODY: &[u8] =
    b"<!doctype html><meta charset=utf-8><title>Owned document B</title><p>B only</p>";
fn cancel(load: WebResourceLoad) {
    let response = WebResourceResponse::new(load.request().url.as_url().clone());
    load.intercept(response).cancel();
}

// Unhandled WebResourceLoad normally means "do not intercept"; even if a test
// assertion fails while A is being held, dropping the fixture must not allow it.
struct Held(Option<WebResourceLoad>);
impl Drop for Held {
    fn drop(&mut self) {
        if let Some(load) = self.0.take() {
            cancel(load);
        }
    }
}
#[derive(Default)]
struct Global {
    calls: Cell<u32>,
}
impl ServoDelegate for Global {
    fn load_web_resource(&self, load: WebResourceLoad) {
        self.calls.set(self.calls.get() + 1);
        cancel(load);
    }
}
#[derive(Clone, Copy, Debug)]
struct Reject {
    revoked: bool,
    repeat: bool,
    wrong_view: bool,
    main: bool,
    redirect: bool,
    get: bool,
    expected: bool,
    crashed: bool,
}
struct Route {
    // The test owner makes a new object for each generation; never reassign
    // this object's view ID to another view, even when the URL is identical.
    expected: Url,
    id: Cell<Option<WebViewId>>,
    revoked: Cell<bool>,
    callbacks: Cell<u32>,
    supplied: Cell<bool>,
    ancillary_cancelled: Cell<u32>,
    unexpected: Cell<Option<Reject>>,
    held: RefCell<Held>,
}
impl Route {
    fn new(url: &Url) -> Rc<Self> {
        Rc::new(Self {
            expected: url.clone(),
            id: Cell::new(None),
            revoked: Cell::new(false),
            callbacks: Cell::new(0),
            supplied: Cell::new(false),
            ancillary_cancelled: Cell::new(0),
            unexpected: Cell::new(None),
            held: RefCell::new(Held(None)),
        })
    }
    fn has_load(&self) -> bool {
        self.held.borrow().0.is_some()
    }
    fn deliver(&self, body: &[u8]) -> bool {
        let Some(load) = self.held.borrow_mut().0.take() else {
            return false;
        };
        if self.revoked.get() {
            cancel(load);
            return false;
        }
        let mut response = WebResourceResponse::new(load.request().url.as_url().clone());
        response
            .headers
            .insert("content-type", "text/html; charset=utf-8".parse().unwrap());
        let mut intercepted = load.intercept(response);
        intercepted.send_body_data(body.to_vec());
        intercepted.finish();
        assert!(!self.supplied.replace(true), "response supplied twice");
        true
    }
}
impl WebViewDelegate for Route {
    fn load_web_resource(&self, view: WebView, load: WebResourceLoad) {
        let already = self.callbacks.replace(self.callbacks.get() + 1);
        let request = load.request();
        // An inert HTML page may still cause Servo to request an auxiliary
        // resource. Only B has been supplied a document. This path cancels;
        // it does not yield a handle, provide bytes, or permit ordinary IO.
        if self.supplied.get()
            && !self.revoked.get()
            && Some(view.id()) == self.id.get()
            && !request.is_for_main_frame
            && !request.is_redirect
            && request.method.as_str() == "GET"
            && request.url.as_url() != &self.expected
            && request.url.as_url().origin() == self.expected.origin()
        {
            cancel(load);
            self.ancillary_cancelled
                .set(self.ancillary_cancelled.get() + 1);
            return;
        }
        if self.revoked.get()
            || already != 0
            || Some(view.id()) != self.id.get()
            || !request.is_for_main_frame
            || request.is_redirect
            || request.method.as_str() != "GET"
            || request.url.as_url() != &self.expected
        {
            self.unexpected.set(Some(Reject {
                revoked: self.revoked.get(),
                repeat: already != 0,
                wrong_view: Some(view.id()) != self.id.get(),
                main: request.is_for_main_frame,
                redirect: request.is_redirect,
                get: request.method.as_str() == "GET",
                expected: request.url.as_url() == &self.expected,
                crashed: false,
            }));
            cancel(load);
            return;
        }
        self.held.borrow_mut().0 = Some(load);
    }
    fn notify_crashed(&self, _: WebView, _: String, _: Option<String>) {
        self.unexpected.set(Some(Reject {
            revoked: self.revoked.get(),
            repeat: false,
            wrong_view: false,
            main: false,
            redirect: false,
            get: false,
            expected: false,
            crashed: true,
        }));
    }
}
fn open(servo: &Servo, route: &Rc<Route>) -> WebView {
    let surface =
        Rc::new(SoftwareRenderingContext::new((128, 80).into()).expect("software surface"));
    surface.make_current().expect("active software surface");
    let view = WebViewBuilder::new(servo, surface)
        .delegate(route.clone())
        .url(route.expected.clone())
        .build();
    assert!(
        route.id.replace(Some(view.id())).is_none(),
        "view already assigned"
    );
    view.show();
    view
}
fn spin(
    servo: &Servo,
    listener: &TcpListener,
    global: &Global,
    routes: &[&Route],
    phase: &str,
    ready: impl Fn() -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        servo.spin_event_loop();
        assert_eq!(
            global.calls.get(),
            0,
            "unexpected uncorrelated global load: {phase}"
        );
        for (index, route) in routes.iter().enumerate() {
            if let Some(Reject {
                revoked,
                repeat,
                wrong_view,
                main,
                redirect,
                get,
                expected,
                crashed,
            }) = route.unexpected.get()
            {
                panic!(
                    "rejected native callback: phase={phase} route={index} callbacks={} revoked={revoked} repeat={repeat} wrong_view={wrong_view} main={main} redirect={redirect} get={get} expected={expected} crashed={crashed}",
                    route.callbacks.get()
                );
            }
        }
        match listener.accept() {
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            _ => panic!("unexpected direct connection to owned fixture: {phase}"),
        }
        if ready() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "missing native observation: {phase}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
#[test]
#[ignore = "the named native CI step runs this binary once with its software surface"]
fn same_url_initial_loads_stay_with_their_fresh_view_delegates() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("owned loopback fixture");
    listener.set_nonblocking(true).unwrap();
    // A real-looking URL that can only point to our listener; both initial
    // requests must be explicitly intercepted before any direct connection.
    let url = Url::parse(&format!(
        "http://127.0.0.1:{}/same",
        listener.local_addr().unwrap().port()
    ))
    .unwrap();
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("TLS provider");
    let servo = ServoBuilder::default()
        .opts(Opts {
            temporary_storage: true,
            ..Opts::default()
        })
        .build();
    let global = Rc::new(Global::default());
    servo.set_delegate(global.clone());
    let a = Route::new(&url);
    let b = Route::new(&url);
    assert!(!a.deliver(b"not available") && !b.deliver(b"not available"));
    let first = open(&servo, &a);
    spin(
        &servo,
        &listener,
        &global,
        &[&a],
        "hold A initial load",
        || a.has_load(),
    );
    let second = open(&servo, &b);
    assert_ne!(first.id(), second.id());
    spin(
        &servo,
        &listener,
        &global,
        &[&a, &b],
        "hold B while A pending",
        || b.has_load(),
    );
    assert!(a.has_load() && b.has_load());
    a.revoked.set(true);
    drop(first);
    assert!(b.deliver(B_BODY));
    spin(
        &servo,
        &listener,
        &global,
        &[&a, &b],
        "B receives its own document",
        || {
            second.load_status() == LoadStatus::Complete
                && second.page_title().as_deref() == Some(B_TITLE)
                && b.ancillary_cancelled.get() > 0
        },
    );
    assert!(a.has_load(), "closed generation lost its pending handle");
    assert!(
        !a.deliver(b"<title>Retired A</title>"),
        "revoked A supplied response bytes"
    );
    assert!(!b.deliver(b"duplicate"), "B's handle was consumed twice");
    spin(
        &servo,
        &listener,
        &global,
        &[&a, &b],
        "after A cancellation",
        || {
            second.load_status() == LoadStatus::Complete
                && second.page_title().as_deref() == Some(B_TITLE)
                && b.ancillary_cancelled.get() > 0
        },
    );
    assert_eq!(a.callbacks.get(), 1);
    assert!(!a.supplied.get() && b.supplied.get());
    assert_eq!(a.ancillary_cancelled.get(), 0);
    assert!(b.ancillary_cancelled.get() > 0);
    assert_eq!(b.callbacks.get(), 1 + b.ancillary_cancelled.get());
    drop(second);
    spin(
        &servo,
        &listener,
        &global,
        &[&a, &b],
        "after B closes",
        || true,
    );
    println!(
        "Aether resource routing: distinct fresh views; B received; A cancelled; ancillary cancelled; direct connections=0"
    );
}
