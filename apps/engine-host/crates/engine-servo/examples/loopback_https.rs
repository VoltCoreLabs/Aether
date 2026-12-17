//! Exercise Servo's normal certificate validation against the owned local HTTPS fixture.
use servo::{
    LoadStatus, NavigationRequest, Opts, RenderingContext, RgbaImage, ServoBuilder, ServoDelegate,
    SoftwareRenderingContext, WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder,
    WebViewDelegate,
};
use std::cell::{Cell, RefCell};
use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

const SIZE: (u32, u32) = (160, 96);
const LIMIT: Duration = Duration::from_secs(10);
const PAGE_TITLE: &str = "Aether Local HTTPS";
// Servo 0.9's default BadCertHTML is used only for SslValidation, rather
// than generic load failures. Never interact with that document.
const CERT_ERROR_TITLE: &str = "Certificate error";
const TRUSTED: &str = "Servo HTTPS: fixture trust rendered CSS";
const REJECTED: &str = "Servo HTTPS: rejected untrusted fixture certificate";

struct Args {
    port: NonZeroU16,
    ca: Option<String>,
}

impl Args {
    fn parse() -> io::Result<Self> {
        fn invalid() -> io::Error {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected fixture port and optional CA path",
            )
        }
        let mut args = std::env::args_os().skip(1);
        let port = args
            .next()
            .and_then(|next| next.into_string().ok())
            .and_then(|next| next.parse().ok())
            .ok_or_else(invalid)?;
        let ca = args
            .next()
            .map(|path| {
                let file = PathBuf::from(path);
                if file.file_name().and_then(|name| name.to_str()) != Some("ca.pem")
                    || !file.is_file()
                {
                    return Err(invalid());
                }
                file.into_os_string().into_string().map_err(|_| invalid())
            })
            .transpose()?;
        if args.next().is_some() {
            return Err(invalid());
        }
        Ok(Self { port, ca })
    }
}

struct FixtureOnly {
    expected: Url,
    refused: Cell<bool>,
    requested_fixture: Cell<bool>,
}

impl FixtureOnly {
    fn load(&self, load: WebResourceLoad) {
        let request = load.request();
        let url = request.url.as_url();
        if allowed_get(
            &self.expected,
            url,
            request.method.as_str(),
            request.is_redirect,
        ) {
            if request.is_for_main_frame && *url == self.expected {
                self.requested_fixture.set(true);
            }
            // Let Servo make and validate the actual HTTPS request.
            return;
        }
        let response = WebResourceResponse::new(url.clone());
        self.refused.set(true);
        load.intercept(response).cancel();
    }
}

impl ServoDelegate for FixtureOnly {
    fn load_web_resource(&self, load: WebResourceLoad) {
        self.load(load);
    }
}

impl WebViewDelegate for FixtureOnly {
    fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
        self.load(load);
    }

    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        if request.url == self.expected {
            request.allow();
        } else {
            self.refused.set(true);
            request.deny();
        }
    }

    fn notify_crashed(&self, _: WebView, _: String, _: Option<String>) {
        self.refused.set(true);
    }
}

fn allowed_get(expected: &Url, url: &Url, method: &str, redirect: bool) -> bool {
    method == "GET"
        && !redirect
        && url.origin() == expected.origin()
        && url.username().is_empty()
        && url.password().is_none()
}

fn visible_fixture(image: &RgbaImage) -> bool {
    image.dimensions() == SIZE
        && image.get_pixel(32, 48).0 == [23, 91, 61, 255]
        && image.get_pixel(128, 48).0 == [38, 104, 144, 255]
}

fn run(args: Args) -> io::Result<&'static str> {
    let trusted = args.ca.is_some();
    let expected = Url::parse(&format!("https://{}:{}/", Ipv4Addr::LOCALHOST, args.port))
        .map_err(io::Error::other)?;
    let policy = Rc::new(FixtureOnly {
        expected: expected.clone(),
        refused: Cell::new(false),
        requested_fixture: Cell::new(false),
    });
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| io::Error::other("could not initialize the Servo TLS provider"))?;
    let servo = ServoBuilder::default()
        .opts(Opts {
            temporary_storage: true,
            certificate_path: args.ca,
            ..Opts::default()
        })
        .build();
    servo.set_delegate(policy.clone());
    let surface = Rc::new(
        SoftwareRenderingContext::new(SIZE.into())
            .map_err(|_| io::Error::other("could not create the software fixture surface"))?,
    );
    surface
        .make_current()
        .map_err(|_| io::Error::other("could not activate the software fixture surface"))?;
    let view = WebViewBuilder::new(&servo, surface)
        .url(expected.clone())
        .delegate(policy.clone())
        .build();
    view.show();

    let result = RefCell::new(None);
    let response = Rc::new(result);
    let mut pending = false;
    let deadline = Instant::now() + LIMIT;
    let outcome = loop {
        servo.spin_event_loop();
        if policy.refused.get() {
            break Err(io::Error::other(
                "fixture departure, redirect or WebView error",
            ));
        }
        let title = view.page_title();
        if policy.requested_fixture.get() && view.load_status() == LoadStatus::Complete {
            match (trusted, title.as_deref()) {
                (false, Some(CERT_ERROR_TITLE)) => break Ok(REJECTED),
                (true, Some(PAGE_TITLE)) if view.url().as_ref() == Some(&expected) => {
                    if !pending {
                        pending = true;
                        let sink = Rc::clone(&response);
                        view.take_screenshot(None, move |image| {
                            sink.replace(Some(image.as_ref().is_ok_and(visible_fixture)));
                        });
                    }
                    if let Some(matches) = response.take() {
                        break if matches {
                            Ok(TRUSTED)
                        } else {
                            Err(io::Error::other(
                                "Servo screenshot lacks the fixture CSS markers",
                            ))
                        };
                    }
                }
                (false, Some(PAGE_TITLE)) | (true, Some(CERT_ERROR_TITLE)) => {
                    break Err(io::Error::other(
                        "unexpected certificate validation outcome",
                    ));
                }
                _ => {}
            }
        }
        if Instant::now() >= deadline {
            break Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "expected Servo HTTPS outcome not observed",
            ));
        }
        view.paint();
        thread::sleep(Duration::from_millis(10));
    };

    drop(view);
    servo.spin_event_loop();
    drop(servo);
    outcome
}

fn main() -> io::Result<()> {
    println!("{}", run(Args::parse()?)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_direct_get_to_this_fixture_origin_is_allowed() {
        let fixture = Url::parse("https://127.0.0.1:49152/").unwrap();
        assert!(allowed_get(&fixture, &fixture, "GET", false));
        for other in [
            "http://127.0.0.1:49152/",
            "https://127.0.0.1:49153/",
            "https://localhost:49152/",
            "https://user@127.0.0.1:49152/",
        ] {
            assert!(!allowed_get(
                &fixture,
                &Url::parse(other).unwrap(),
                "GET",
                false
            ));
        }
        assert!(!allowed_get(&fixture, &fixture, "GET", true));
        assert!(!allowed_get(&fixture, &fixture, "POST", false));
    }

    #[test]
    fn viewport_marker_requires_the_two_colors_and_exact_extent() {
        let mut image = RgbaImage::new(SIZE.0, SIZE.1);
        assert!(!visible_fixture(&image));
        image.put_pixel(32, 48, [23, 91, 61, 255].into());
        assert!(!visible_fixture(&image));
        image.put_pixel(128, 48, [38, 104, 144, 255].into());
        assert!(visible_fixture(&image));
        assert!(!visible_fixture(&RgbaImage::new(1, 1)));
    }
}
