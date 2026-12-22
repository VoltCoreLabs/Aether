#[cfg(any(windows, target_os = "linux"))]
mod gpu;
mod input;
#[cfg(feature = "local-views")]
pub mod local_views;
use browser_engine::BrowserEngine;
pub use input::Action;
use servo::{
    DeviceIntPoint, DeviceIntRect, RenderingContext, ServoBuilder, SoftwareRenderingContext,
    WebView, WebViewBuilder, WebViewDelegate,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Duration;
#[derive(Clone)]
struct Wake(SyncSender<()>);
impl servo::EventLoopWaker for Wake {
    fn clone_box(&self) -> Box<dyn servo::EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        let _ = self.0.try_send(());
    }
}

/// Back and forward availability last reported by a visible Servo view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryAvailability {
    pub back: bool,
    pub forward: bool,
}

// One coalescing state per surface. A layout change may request a repaint
// of known content, but cannot manufacture the first Servo notification.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FrameState {
    #[default]
    AwaitingFirst,
    Ready,
    Consumed,
}

#[derive(Default)]
struct Probe {
    title: RefCell<Option<String>>,
    history: Cell<Option<HistoryAvailability>>,
    frame: Cell<FrameState>,
    hidden: Cell<bool>,
    events: RefCell<Vec<Event>>,
    local_port: Cell<Option<u16>>,
    blocked_popups: Cell<u32>,
    #[cfg(feature = "local-views")]
    traversal: RefCell<std::rc::Weak<local_views::NativeTraversal>>,
}

#[derive(Debug)]
pub enum Event {
    Title(Option<String>),
    Url(url::Url),
    Load(servo::LoadStatus),
    PageZoom(u16),
    Error(String),
    Cursor(servo::Cursor),
}
impl Event {
    pub fn wire_message(&self) -> String {
        match self {
            Self::Title(Some(title)) => format!("AETHER_TITLE={title}"),
            Self::Title(None) => "AETHER_TITLE=".into(),
            Self::Url(url) => format!("AETHER_URL={url}"),
            Self::Load(status) => format!("AETHER_LOAD={status:?}"),
            Self::PageZoom(percent) => format!("AETHER_ZOOM={percent}"),
            Self::Error(error) => format!("AETHER_ERROR={error}"),
            Self::Cursor(cursor) => format!("Cursor({cursor:?})"),
        }
    }
}
impl Probe {
    fn hide_view(&self, view: &WebView) {
        self.hidden.set(true);
        // A cursor change queued just before Hide belongs to the old surface.
        self.events
            .borrow_mut()
            .retain(|event| !matches!(event, Event::Cursor(_)));
        view.set_focused(false);
        view.hide();
    }

    #[cfg(feature = "local-views")]
    fn request_repaint(&self) {
        if self.frame.get() == FrameState::Consumed {
            self.frame.set(FrameState::Ready);
        }
    }
}

impl WebViewDelegate for Probe {
    #[cfg(feature = "local-views")]
    fn notify_traversal_complete(&self, view: WebView, id: servo::TraversalId) {
        if let Some(wait) = self.traversal.borrow().upgrade() {
            wait.observe(view.id(), id);
        }
    }

    fn notify_history_changed(&self, view: WebView, _: Vec<url::Url>, _: usize) {
        self.history.set(Some(HistoryAvailability {
            back: view.can_go_back(),
            forward: view.can_go_forward(),
        }));
    }

    fn notify_url_changed(&self, _: WebView, url: url::Url) {
        self.events.borrow_mut().push(Event::Url(url));
    }
    fn notify_load_status_changed(&self, _: WebView, status: servo::LoadStatus) {
        self.events.borrow_mut().push(Event::Load(status));
    }
    fn notify_crashed(&self, _: WebView, reason: String, _: Option<String>) {
        self.events.borrow_mut().push(Event::Error(reason));
    }

    fn notify_page_title_changed(&self, _: WebView, title: Option<String>) {
        self.events.borrow_mut().push(Event::Title(title.clone()));
        self.title.replace(title);
    }
    fn notify_cursor_changed(&self, _: WebView, cursor: servo::Cursor) {
        if !self.hidden.get() {
            self.events.borrow_mut().push(Event::Cursor(cursor));
        }
    }
    fn request_create_new(&self, _: WebView, request: servo::CreateNewWebViewRequest) {
        // Servo 0.9 denies the request when dropped without building a view.
        // Never redirect a popup to its parent while multiple windows are unsupported.
        drop(request);
        self.blocked_popups
            .set(self.blocked_popups.get().saturating_add(1));
    }

    fn request_navigation(&self, _: WebView, request: servo::NavigationRequest) {
        let allowed = self.local_port.get().is_some_and(|port| {
            is_allowed_local_url(std::num::NonZeroU16::new(port), &request.url)
        });
        if allowed {
            request.allow();
        } else {
            request.deny();
        }
    }
    fn notify_new_frame_ready(&self, _: WebView) {
        self.frame.set(FrameState::Ready);
    }
}

impl Engine {
    // An unfocused view can still be visible (for example while editing the
    // address bar). Only a hidden view must reject all input and readback.
    fn visible_view(&self) -> Option<&WebView> {
        self.view.as_ref().filter(|_| !self.probe.hidden.get())
    }

    /// None means there is no visible view with a reported history state yet.
    pub fn history_availability(&self) -> Option<HistoryAvailability> {
        self.visible_view().and_then(|_| self.probe.history.get())
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) -> bool {
        let Some(view) = self.view.as_ref() else {
            return false;
        };
        if !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
            || !(0.5..=4.).contains(&scale)
        {
            return false;
        }
        let mut factor = view.hidpi_scale_factor();
        factor.0 = scale;
        view.set_hidpi_scale_factor(factor);
        view.resize((width, height).into());
        self.size = (width, height);
        true
    }

    /// Physical backing extent recorded by this software view.
    #[cfg(feature = "local-views")]
    pub fn configured_extent(&self) -> (u32, u32) {
        self.size
    }

    /// The callback owns the actual screenshot that Servo captures after its
    /// display-list and paint readiness checks. A repaint request by itself
    /// does not establish that the current CSS layout reflects a resize.
    pub fn request_ready_screenshot(
        &self,
        reply: impl FnOnce(Option<servo::RgbaImage>) + 'static,
    ) -> bool {
        let Some(view) = self.visible_view() else {
            return false;
        };
        view.take_screenshot(None, |result| reply(result.ok()));
        true
    }

    /// Pump pending screenshot paint without making a second RGBA copy.
    /// The result records a paint call, not readiness or screenshot completion.
    pub fn paint_pending_screenshot(&self) -> bool {
        if let Some(view) = self.visible_view()
            && self.probe.frame.get() == FrameState::Ready
        {
            self.probe.frame.set(FrameState::Consumed);
            view.paint();
            true
        } else {
            false
        }
    }

    /// Take a visible frame, distinguishing idle readback from a failed pixel read.
    pub fn try_take_frame(&self) -> Result<Option<Vec<u8>>, &'static str> {
        let frame = &self.probe.frame;
        read_ready_frame(self.visible_view(), frame, |view| {
            Ok(read_view_frame(
                view,
                self.context.as_ref(),
                self.size,
                frame,
            ))
        })
    }

    /// Dimensions of the current document's decoded icon, without copying pixel data.
    pub fn favicon_size(&self) -> Option<(u32, u32)> {
        self.view
            .as_ref()?
            .favicon()
            .map(|icon| (icon.width, icon.height))
    }

    pub fn set_page_zoom(&self, percent: u16) -> bool {
        let Some(view) = self.visible_view() else {
            return false;
        };
        if !(50..=300).contains(&percent) {
            return false;
        }
        let factor = f32::from(percent) / 100.;
        view.set_page_zoom(factor);
        if (view.page_zoom() - factor).abs() >= 0.001 {
            return false;
        }
        self.probe
            .events
            .borrow_mut()
            .push(Event::PageZoom(percent));
        true
    }

    pub fn notifier(&self) -> impl Fn() + Send + 'static {
        let tx = self.tx.clone();
        move || {
            let _ = tx.try_send(());
        }
    }
    /// Number of denied auxiliary views since the current WebView was opened.
    /// No URLs or per-request data are retained. Closing the view clears it.
    pub fn blocked_popup_count(&self) -> u32 {
        self.probe.blocked_popups.get()
    }

    pub fn events(&self) -> Vec<Event> {
        self.probe.events.take()
    }
    pub fn wait(&self, timeout: Duration) -> bool {
        self.rx.recv_timeout(timeout).is_ok()
    }
}
pub struct Engine {
    size: (u32, u32),
    local_port: Option<std::num::NonZeroU16>,
    rx: Receiver<()>,
    tx: SyncSender<()>,
    view: Option<WebView>,
    probe: Rc<Probe>,
    context: Rc<dyn RenderingContext>,
    engine: servo::Servo,
    #[cfg(any(windows, target_os = "linux"))]
    _host: Option<gpu::Host>,
}

fn is_allowed_local_url(port: Option<std::num::NonZeroU16>, url: &url::Url) -> bool {
    port.is_some_and(|port| {
        url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == Some(port.get())
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn start(wake: Wake) -> servo::Servo {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("TLS provider");
    ServoBuilder::default()
        .event_loop_waker(Box::new(wake))
        .build()
}

pub fn lifecycle_smoke() {
    start(Wake(sync_channel(1).0)).spin_event_loop();
}

pub fn create() -> Engine {
    #[cfg(any(windows, target_os = "linux"))]
    let gpu = if std::env::var_os("AETHER_GPU").as_deref() == Some(std::ffi::OsStr::new("1")) {
        gpu::create()
            .map_err(|err| eprintln!("Aether GPU unavailable: {err}; falling back"))
            .ok()
    } else {
        None
    };
    let software = || -> Rc<dyn RenderingContext> {
        Rc::new(SoftwareRenderingContext::new((320u32, 180u32).into()).expect("surface"))
    };
    #[cfg(any(windows, target_os = "linux"))]
    let (context, host) = match gpu {
        Some((ctx, host)) => (ctx, Some(host)),
        None => (software(), None),
    };
    #[cfg(not(any(windows, target_os = "linux")))]
    let context = software();
    context.make_current().expect("current surface");
    let (tx, rx) = sync_channel(1);
    Engine {
        size: (320, 180),
        local_port: None,
        rx,
        tx: tx.clone(),
        view: None,
        probe: Rc::default(),
        context,
        engine: start(Wake(tx)),
        #[cfg(any(windows, target_os = "linux"))]
        _host: host,
    }
}

fn read_ready_frame<V, T>(
    visible: Option<&V>,
    frame: &Cell<FrameState>,
    read: impl FnOnce(&V) -> Result<Option<T>, &'static str>,
) -> Result<Option<T>, &'static str> {
    let Some(view) = visible.filter(|_| frame.get() == FrameState::Ready) else {
        return Ok(None);
    };
    read(view)?.map(Some).ok_or("read ready local surface")
}

fn read_view_frame(
    view: &WebView,
    context: &dyn RenderingContext,
    size: (u32, u32),
    frame: &Cell<FrameState>,
) -> Option<Vec<u8>> {
    frame.set(FrameState::Consumed);
    view.paint();
    let rect = DeviceIntRect::new(
        DeviceIntPoint::origin(),
        DeviceIntPoint::new(size.0 as i32, size.1 as i32),
    );
    let image = context.read_to_image(rect)?;
    context.present();
    Some(image.into_raw())
}

impl BrowserEngine for Engine {
    fn open_local(&mut self, port: std::num::NonZeroU16) {
        self.close();
        self.probe = Rc::default();
        self.probe.local_port.set(Some(port.get()));
        let view = WebViewBuilder::new(&self.engine, self.context.clone())
            .url(
                format!("http://127.0.0.1:{port}/")
                    .parse()
                    .expect("local URL"),
            )
            .delegate(self.probe.clone())
            .build();
        view.show();
        self.view = Some(view);
        self.local_port = Some(port);
    }

    fn navigate(&self, url: url::Url) -> bool {
        if !is_allowed_local_url(self.local_port, &url) {
            return false;
        }
        let Some(view) = &self.view else {
            return false;
        };
        view.load(url);
        true
    }

    fn tick(&mut self) {
        self.engine.spin_event_loop();
    }
    fn title(&self) -> Option<String> {
        self.probe.title.borrow().clone()
    }
    fn take_frame(&self) -> Option<Vec<u8>> {
        // Preserve the existing infallible BrowserEngine/AE01 contract.
        self.try_take_frame().ok().flatten()
    }

    fn go_back(&self) {
        if let Some(view) = self.visible_view()
            && view.can_go_back()
        {
            view.go_back(1);
        }
    }

    fn go_forward(&self) {
        if let Some(view) = self.visible_view()
            && view.can_go_forward()
        {
            view.go_forward(1);
        }
    }

    fn reload(&self) {
        if let Some(view) = self.visible_view() {
            view.reload();
        }
    }

    fn can_go_back(&self) -> bool {
        self.view.as_ref().is_some_and(WebView::can_go_back)
    }

    fn can_go_forward(&self) -> bool {
        self.view.as_ref().is_some_and(WebView::can_go_forward)
    }

    fn hide(&self) {
        if let Some(view) = self.visible_view() {
            self.probe.hide_view(view);
        }
    }

    fn show(&self) {
        if let Some(view) = &self.view {
            self.probe.hidden.set(false);
            view.show();
            view.set_focused(true);
        }
    }

    fn close(&mut self) {
        if self.view.take().is_some() {
            self.tick();
            self.probe = Rc::default();
        }
    }

    fn shutdown(mut self) {
        self.close();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use servo::EventLoopWaker;
    #[test]
    fn hidden_or_unready_frame_does_not_read() {
        let view = ();
        let frame = Cell::new(FrameState::Ready);
        assert_eq!(
            read_ready_frame(None::<&()>, &frame, |_| -> Result<Option<()>, _> {
                panic!("must not read a hidden frame")
            }),
            Ok(None)
        );
        assert!(frame.get() == FrameState::Ready);
        for state in [FrameState::AwaitingFirst, FrameState::Consumed] {
            frame.set(state);
            assert_eq!(
                read_ready_frame(Some(&view), &frame, |_| -> Result<Option<()>, _> {
                    panic!("must not read an unready frame")
                }),
                Ok(None)
            );
            assert!(frame.get() == state);
        }
    }

    #[test]
    fn ready_frame_returns_pixels_or_explicit_readback_error() {
        let frame = Cell::new(FrameState::Ready);
        let pixels = [1, 2, 3, 255];
        assert_eq!(
            read_ready_frame(Some(&pixels), &frame, |rgba| {
                frame.set(FrameState::Consumed);
                Ok(Some(*rgba))
            }),
            Ok(Some(pixels))
        );
        assert_eq!(
            read_ready_frame(Some(&pixels), &frame, |_| -> Result<Option<()>, _> {
                panic!("must not read the same notification twice")
            }),
            Ok(None)
        );
        frame.set(FrameState::Ready);
        assert_eq!(
            read_ready_frame(Some(&pixels), &frame, |_| {
                frame.set(FrameState::Consumed);
                Ok(None::<[u8; 4]>)
            }),
            Err("read ready local surface")
        );
        assert!(frame.get() == FrameState::Consumed);
    }

    #[test]
    fn wake_bursts_coalesce_and_closed_receiver_is_safe() {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let wake = Wake(tx);
        wake.wake();
        wake.clone_box().wake();
        assert_eq!(rx.try_recv(), Ok(()));
        assert!(rx.try_recv().is_err());
        drop(rx);
        wake.wake();
    }

    #[test]
    fn local_navigation_requires_the_exact_loopback_origin() {
        let port = std::num::NonZeroU16::new(8080);
        for allowed in [
            "http://127.0.0.1:8080/",
            "http://127.0.0.1:8080/about?q=local",
        ] {
            assert!(is_allowed_local_url(
                port,
                &url::Url::parse(allowed).unwrap()
            ));
        }
        for denied in [
            "https://127.0.0.1:8080/",
            "http://127.0.0.1:8081/",
            "http://localhost:8080/",
            "http://127.0.0.1:8080@attacker.example/",
            "http://attacker.example/",
        ] {
            assert!(!is_allowed_local_url(
                port,
                &url::Url::parse(denied).unwrap()
            ));
        }
    }
}
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn rejects_software_renderers() {
    for name in [
        "",
        "llvmpipe (LLVM)",
        "Microsoft Basic Render Driver",
        "GDI Generic",
        "SwiftShader",
    ] {
        assert!(!gpu::hardware_candidate(name));
    }
    assert!(gpu::hardware_candidate("NVIDIA GeForce RTX 5070"));
}
