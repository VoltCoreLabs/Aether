mod input;
use browser_engine::BrowserEngine;
pub use input::Action;
use servo::{
    DeviceIntPoint, DeviceIntRect, RenderingContext, ServoBuilder, SoftwareRenderingContext,
    WebView, WebViewBuilder, WebViewDelegate,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Default)]
struct Probe {
    cursor: Cell<Option<servo::Cursor>>,
    title: RefCell<Option<String>>,
    frame: Cell<bool>,
}

impl WebViewDelegate for Probe {
    fn notify_page_title_changed(&self, _: WebView, title: Option<String>) {
        self.title.replace(title);
    }
    fn notify_cursor_changed(&self, _: WebView, cursor: servo::Cursor) {
        self.cursor.set(Some(cursor));
    }
    fn notify_new_frame_ready(&self, _: WebView) {
        self.frame.set(true);
    }
}

pub struct Engine {
    view: Option<WebView>,
    probe: Rc<Probe>,
    context: Rc<SoftwareRenderingContext>,
    engine: servo::Servo,
}

fn start() -> servo::Servo {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("TLS provider");
    ServoBuilder::default().build()
}

pub fn lifecycle_smoke() {
    start().spin_event_loop();
}

pub fn create() -> Engine {
    let context = Rc::new(SoftwareRenderingContext::new((320u32, 180u32).into()).expect("surface"));
    context.make_current().expect("current surface");
    Engine {
        view: None,
        probe: Rc::default(),
        context,
        engine: start(),
    }
}

impl BrowserEngine for Engine {
    fn open_local(&mut self, port: std::num::NonZeroU16) {
        self.close();
        self.probe = Rc::default();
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
    }

    fn tick(&mut self) {
        self.engine.spin_event_loop();
    }
    fn title(&self) -> Option<String> {
        self.probe.title.borrow().clone()
    }
    fn take_frame(&self) -> Option<Vec<u8>> {
        let view = self.view.as_ref()?;
        if !self.probe.frame.replace(false) {
            return None;
        }
        view.paint();
        let rect = DeviceIntRect::new(DeviceIntPoint::origin(), DeviceIntPoint::new(320, 180));
        let image = self.context.read_to_image(rect)?;
        self.context.present();
        Some(image.into_raw())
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
