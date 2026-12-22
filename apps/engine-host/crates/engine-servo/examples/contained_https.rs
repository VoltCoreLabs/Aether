//! Synthetic-only native loader driver. Its separate Linux harness owns the
//! network namespace, fixed CONNECT relay, HTTPS fixture and external counters.
//! No intercepted bytes, real user profile, public URL or configurable target.
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, pem::PemObject};
use servo::{
    AuthenticationRequest, LoadStatus, NavigationRequest, Opts, PermissionRequest, Preferences,
    RenderingContext, RgbaImage, ServoBuilder, ServoDelegate, SoftwareRenderingContext,
    WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate, WebViewId,
};
use url::Url;

const FIXTURE: &str = "https://aether-fixture.invalid/";
const PROXY: &str = "http://127.0.0.1:18443";
const CA: &str = "/fixture/ca.pem";
const TITLE: &str = "Aether Contained HTTPS";
const SIZE: (u32, u32) = (160, 96);

fn guard() -> Result<(), &'static str> {
    // Refuse accidental execution on a regular host. This check is not a
    // sandbox: the outer harness must independently establish the topology.
    if !cfg!(target_os = "linux") || std::env::args_os().count() != 1 {
        return Err("isolated Linux fixture without arguments required");
    }
    let devices = fs::read_dir("/sys/class/net")
        .map_err(|_| "cannot inspect namespace")?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<io::Result<Vec<_>>>()
        .map_err(|_| "cannot inspect namespace")?;
    if devices.len() != 1 || devices[0] != OsStr::new("lo") {
        return Err("loopback-only fixture namespace required");
    }
    for key in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
        "SSLKEYLOGFILE",
        "HOST_FILE",
    ] {
        if std::env::var_os(key).is_some_and(|v| !v.is_empty()) {
            return Err("ambient network configuration is not supported");
        }
    }
    let meta = fs::symlink_metadata(CA).map_err(|_| "missing fixture CA")?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 16 * 1024 {
        return Err("separate fixture CA file required");
    }
    // A missing/unreadable CA must fail before Servo can choose its default
    // certificate store. The harness mounts only this public test CA read-only.
    let bytes = fs::read(CA).map_err(|_| "unreadable fixture CA")?;
    let mut certs = CertificateDer::pem_slice_iter(&bytes);
    let Some(Ok(cert)) = certs.next() else {
        return Err("missing fixture CA");
    };
    if certs.next().is_some() || rustls::RootCertStore::empty().add(cert).is_err() {
        return Err("exactly one usable fixture CA required");
    }
    Ok(())
}

fn cancel(load: WebResourceLoad) {
    let response = WebResourceResponse::new(load.request().url.as_url().clone());
    load.intercept(response).cancel();
}

struct Policy {
    url: Url,
    view: Cell<Option<WebViewId>>,
    started: Cell<bool>,
    repaint: Cell<bool>,
    failed: Cell<bool>,
    ancillary: Cell<u32>,
}

impl ServoDelegate for Policy {
    fn load_web_resource(&self, load: WebResourceLoad) {
        self.failed.set(true);
        cancel(load);
    }
}

impl WebViewDelegate for Policy {
    fn notify_new_frame_ready(&self, view: WebView) {
        if self.view.get() == Some(view.id()) {
            self.repaint.set(true);
        }
    }

    fn load_web_resource(&self, view: WebView, load: WebResourceLoad) {
        let req = load.request();
        let same_view = self.view.get() == Some(view.id());
        let target = req.url.as_url();
        let get = req.method.as_str() == "GET" && !req.is_redirect;
        let clean = req.referrer_url.is_none()
            && ["cookie", "authorization", "proxy-authorization", "referer"]
                .iter()
                .all(|key| !req.headers.contains_key(*key));
        if same_view
            && !self.failed.get()
            && !self.started.get()
            && get
            && clean
            && req.is_for_main_frame
            && target == &self.url
        {
            self.started.set(true);
            println!("fixture-stage request");
            // Dropping ONLY this checked request tells Servo to perform its
            // actual HTTPS load. No synthetic response is supplied.
            return;
        }
        let ancillary = same_view
            && self.started.get()
            && !self.failed.get()
            && get
            && !req.is_for_main_frame
            && target != &self.url
            && target.origin() == self.url.origin();
        cancel(load);
        if ancillary {
            self.ancillary.set(self.ancillary.get().saturating_add(1));
        } else {
            self.failed.set(true);
        }
    }

    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        // The embedder supplies the sole initial command in WebViewBuilder.
        self.failed.set(true);
        request.deny();
    }

    fn request_permission(&self, _: WebView, request: PermissionRequest) {
        self.failed.set(true);
        request.deny();
    }

    fn request_authentication(&self, _: WebView, _: AuthenticationRequest) {
        // The default response on drop is no credentials, including proxy auth.
        self.failed.set(true);
    }

    fn notify_crashed(&self, _: WebView, _: String, _: Option<String>) {
        self.failed.set(true);
    }
}

fn markers(image: &RgbaImage) -> bool {
    image.dimensions() == SIZE
        && image.get_pixel(32, 48).0 == [23, 91, 61, 255]
        && image.get_pixel(128, 48).0 == [38, 104, 144, 255]
}

fn run() -> Result<u32, &'static str> {
    println!("fixture-stage entry");
    guard()?;
    println!("fixture-stage guarded");
    let policy = Rc::new(Policy {
        url: Url::parse(FIXTURE).expect("fixed fixture URL"),
        view: Cell::new(None),
        started: Cell::new(false),
        repaint: Cell::new(false),
        failed: Cell::new(false),
        ancillary: Cell::new(0),
    });
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "TLS provider initialization failed")?;
    let servo = ServoBuilder::default()
        .preferences(Preferences {
            network_http_proxy_uri: PROXY.to_owned(),
            network_https_proxy_uri: PROXY.to_owned(),
            network_http_no_proxy: String::new(),
            ..Preferences::default()
        })
        .opts(Opts {
            temporary_storage: true,
            certificate_path: Some(CA.to_owned()),
            ..Opts::default()
        })
        .build();
    println!("fixture-stage servo");
    servo.set_delegate(policy.clone());
    let surface = Rc::new(
        SoftwareRenderingContext::new(SIZE.into()).map_err(|_| "software surface unavailable")?,
    );
    surface
        .make_current()
        .map_err(|_| "software surface unavailable")?;
    println!("fixture-stage surface");
    let view = WebViewBuilder::new(&servo, surface)
        .delegate(policy.clone())
        .url(policy.url.clone())
        .build();
    policy.view.set(Some(view.id()));
    println!("fixture-stage view");
    view.show();

    let result = Rc::new(RefCell::new(None));
    let mut waiting = false;
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        servo.spin_event_loop();
        if policy.failed.get() {
            return Err("request outside the synthetic contract");
        }
        if policy.started.get()
            && view.load_status() == LoadStatus::Complete
            && view.page_title().as_deref() == Some(TITLE)
            && view.url().as_ref() == Some(&policy.url)
        {
            if !waiting {
                waiting = true;
                println!("fixture-stage document");
                let result = result.clone();
                view.take_screenshot(None, move |image| {
                    println!("fixture-stage screenshot");
                    result.replace(Some(image.as_ref().is_ok_and(markers)));
                });
            }
            if let Some(ok) = result.take() {
                if !ok {
                    return Err("fixture screenshot did not match");
                }
                return Ok(policy.ancillary.get());
            }
        }
        if Instant::now() >= until {
            return Err("missing complete native fixture document and pixels");
        }
        // Servo marks the WebView dirty; the embedder must service that
        // notification for Painter to deliver a ready screenshot callback.
        if policy.repaint.replace(false) {
            view.paint();
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(count) => {
            println!("Servo HTTPS: ancillary cancelled={count}");
            println!("Servo HTTPS: contained synthetic GET rendered exact fixture");
            std::process::ExitCode::SUCCESS
        }
        Err(stage) => {
            // Fixed diagnostics only; never print request/headers, certs or paths.
            println!("Servo HTTPS: contained synthetic fixture failed: {stage}");
            std::process::ExitCode::FAILURE
        }
    }
}
