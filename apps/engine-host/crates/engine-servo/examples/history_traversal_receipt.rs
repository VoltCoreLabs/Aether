//! Real Servo traversal IDs for two locally owned WebViews; not a document-commit signal.
#[path = "../../../src/local_pages.rs"]
mod local_pages;
#[path = "../../../src/page_server.rs"]
mod page_server;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use servo::{
    LoadStatus, NavigationRequest, Opts, Preferences, RenderingContext, Servo, ServoBuilder,
    ServoDelegate, SoftwareRenderingContext, TraversalId, WebResourceLoad, WebResourceResponse,
    WebView, WebViewBuilder, WebViewDelegate, WebViewId,
};
use url::Url;

fn cancel(load: WebResourceLoad) {
    let reply = WebResourceResponse::new(load.request().url.as_url().clone());
    load.intercept(reply).cancel();
}

struct Global;
impl ServoDelegate for Global {
    fn load_web_resource(&self, load: WebResourceLoad) {
        cancel(load);
    }
}

// One per owned test session. The opaque Servo token never leaves this process.
// This tiny observer is not the AE02 producer or a registry/document commit.
#[derive(Default)]
struct Match {
    pending: Option<(WebViewId, TraversalId, u8)>,
    finished: Option<u8>,
}
impl Match {
    fn arm(&mut self, view: WebViewId, token: TraversalId, request: u8) {
        self.finished = None;
        self.pending = Some((view, token, request));
    }
    fn observe(&mut self, view: WebViewId, token: &TraversalId) -> bool {
        if let Some((_, _, request)) = self.pending.take_if(|(v, id, _)| *v == view && id == token)
        {
            self.finished = Some(request);
            return true;
        }
        false
    }
    fn invalidate(&mut self) {
        self.pending = None;
        self.finished = None;
    }
}

struct Observer {
    root: Url,
    about: Url,
    owner: RefCell<Match>,
    expected_declined: RefCell<Option<(WebViewId, TraversalId)>>,
    declined_seen: Cell<bool>,
    unexpected: Cell<bool>,
}
impl Observer {
    fn accepts_url(&self, url: &Url) -> bool {
        url == &self.root || url == &self.about
    }
}
impl WebViewDelegate for Observer {
    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        if self.accepts_url(&request.url) {
            request.allow();
        } else {
            request.deny();
            self.unexpected.set(true);
        }
    }
    fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
        let request = load.request();
        let url = request.url.as_url();
        let own_icon = !request.is_for_main_frame
            && url.origin() == self.root.origin()
            && matches!(url.path(), "/aether-icon.png" | "/favicon.ico")
            && url.query().is_none()
            && url.fragment().is_none()
            && url.username().is_empty()
            && url.password().is_none();
        if request.method.as_str() != "GET"
            || request.is_redirect
            || !(self.accepts_url(url) || own_icon)
        {
            cancel(load);
            self.unexpected.set(true);
        }
    }
    fn notify_traversal_complete(&self, view: WebView, token: TraversalId) {
        let view = view.id();
        if !self.owner.borrow_mut().observe(view, &token) {
            if self
                .expected_declined
                .borrow_mut()
                .take_if(|(v, t)| *v == view && *t == token)
                .is_some()
            {
                self.declined_seen.set(true);
            } else {
                self.unexpected.set(true);
            }
        }
    }
    fn notify_crashed(&self, _: WebView, _: String, _: Option<String>) {
        self.unexpected.set(true);
    }
}

fn open(servo: &Servo, probe: &Rc<Observer>) -> WebView {
    let surface = Rc::new(SoftwareRenderingContext::new((160u32, 96u32).into()).unwrap());
    surface.make_current().unwrap();
    let view = WebViewBuilder::new(servo, surface)
        .url(probe.root.clone())
        .delegate(probe.clone())
        .build();
    view.show();
    view
}

fn until(
    servo: &Servo,
    probe: &Observer,
    stage: &'static str,
    mut satisfied: impl FnMut() -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        servo.spin_event_loop();
        assert!(!probe.unexpected.get(), "unexpected event during {stage}");
        if satisfied() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out: {stage}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn is_page(view: &WebView, url: &Url, title: &str) -> bool {
    view.load_status() == LoadStatus::Complete
        && view.url().as_ref() == Some(url)
        && view.page_title().as_deref() == Some(title)
}

fn main() {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("TLS provider");
    let pages = page_server::PageServer::start(None).expect("owned loopback fixture");
    let root = Url::parse(&format!("http://127.0.0.1:{}/", pages.port())).unwrap();
    let probe = Rc::new(Observer {
        about: root.join("about").unwrap(),
        root,
        owner: RefCell::default(),
        expected_declined: RefCell::default(),
        declined_seen: Cell::new(false),
        unexpected: Cell::new(false),
    });
    let servo = ServoBuilder::default()
        .opts(Opts {
            temporary_storage: true,
            ..Opts::default()
        })
        .preferences(Preferences {
            network_http_proxy_uri: String::new(),
            network_https_proxy_uri: String::new(),
            network_http_no_proxy: "*".to_owned(),
            ..Preferences::default()
        })
        .build();
    servo.set_delegate(Rc::new(Global));
    let a = open(&servo, &probe);
    let b = open(&servo, &probe);
    until(&servo, &probe, "two start pages", || {
        is_page(&a, &probe.root, "Aether") && is_page(&b, &probe.root, "Aether")
    });
    a.load(probe.about.clone());
    b.load(probe.about.clone());
    until(&servo, &probe, "two about pages", || {
        is_page(&a, &probe.about, "О проекте — Aether")
            && is_page(&b, &probe.about, "О проекте — Aether")
            && a.can_go_back()
            && b.can_go_back()
    });
    let back = a.go_back(1);
    let foreign = b.go_back(1);
    assert!(a.id() != b.id() && back != foreign);
    probe.owner.borrow_mut().arm(a.id(), back.clone(), 1);
    *probe.expected_declined.borrow_mut() = Some((b.id(), foreign));
    until(&servo, &probe, "exact Back and foreign rejection", || {
        probe.owner.borrow().finished == Some(1)
            && probe.declined_seen.get()
            && is_page(&a, &probe.root, "Aether")
            && is_page(&b, &probe.root, "Aether")
            && a.can_go_forward()
    });
    let forward = a.go_forward(1);
    assert!(back != forward);
    probe.owner.borrow_mut().arm(a.id(), forward.clone(), 2);
    // Compare each identity dimension separately; a late completion must not
    // retire the current operation even when the WebView itself is unchanged.
    assert!(!probe.owner.borrow_mut().observe(a.id(), &back));
    assert!(!probe.owner.borrow_mut().observe(b.id(), &forward));
    until(&servo, &probe, "exact Forward", || {
        probe.owner.borrow().finished == Some(2) && is_page(&a, &probe.about, "О проекте — Aether")
    });
    assert!(!probe.owner.borrow_mut().observe(a.id(), &forward));
    // Servo also reports completion for an out-of-range request. The callback
    // identifies a finished operation, not a successful move or document commit.
    assert!(!a.can_go_forward());
    let at_end = a.go_forward(1);
    probe.owner.borrow_mut().arm(a.id(), at_end, 3);
    until(&servo, &probe, "terminal no-op", || {
        probe.owner.borrow().finished == Some(3)
    });
    assert!(is_page(&a, &probe.about, "О проекте — Aether") && !a.can_go_forward());
    // Revoke the logical receiver before a real pending operation reports.
    // Keep the WebView alive to make its late callback observable, then close it.
    let retired = a.go_back(1);
    probe.owner.borrow_mut().arm(a.id(), retired.clone(), 4);
    probe.owner.borrow_mut().invalidate();
    probe.declined_seen.set(false);
    *probe.expected_declined.borrow_mut() = Some((a.id(), retired));
    until(&servo, &probe, "revoked pending traversal", || {
        probe.declined_seen.get()
    });
    assert!(probe.owner.borrow().finished.is_none());
    drop((a, b));
    servo.spin_event_loop();
    drop(servo);
    pages.shutdown().expect("owned loopback fixture shutdown");
    println!(
        "Servo traversal: exact Back and Forward; foreign, stale, duplicate and revoked receipts rejected"
    );
}
