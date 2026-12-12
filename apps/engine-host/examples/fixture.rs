use servo::{
    DeviceIntPoint, DeviceIntRect, RenderingContext, ServoBuilder, SoftwareRenderingContext,
    WebView, WebViewBuilder, WebViewDelegate,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Probe {
    ready: Cell<bool>,
    frame: Cell<bool>,
}

impl WebViewDelegate for Probe {
    fn notify_page_title_changed(&self, _: WebView, title: Option<String>) {
        self.ready
            .set(title.as_deref() == Some("Aether: Servo DOM ready"));
    }

    fn notify_new_frame_ready(&self, _: WebView) {
        self.frame.set(true);
    }
}

fn main() {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("TLS provider");
    let context = Rc::new(SoftwareRenderingContext::new((320u32, 180u32).into()).expect("surface"));
    context.make_current().expect("current surface");
    let engine = ServoBuilder::default().build();
    let probe = Rc::new(Probe::default());
    // Only the embedded fixture is accepted. No network or file-system origin.
    let html = include_str!("../../../tests/fixtures/smoke.html");
    let url = format!("data:text/html;charset=utf-8,{}", html.replace('#', "%23"));
    let view = WebViewBuilder::new(&engine, context.clone())
        .url(url.parse().expect("fixture URL"))
        .delegate(probe.clone())
        .build();
    view.show();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut painted = false;
    while Instant::now() < deadline {
        engine.spin_event_loop();
        if probe.frame.replace(false) {
            view.paint();
            let rect = DeviceIntRect::new(DeviceIntPoint::origin(), DeviceIntPoint::new(320, 180));
            let image = context.read_to_image(rect).expect("frame readback");
            let background = image.pixels().filter(|p| p.0 == [18, 24, 39, 255]).count();
            painted = background > 320 * 90 && background < 320 * 180;
            context.present();
        }
        if probe.ready.get() && painted {
            println!("Aether: Servo DOM ready; 320x180 non-uniform frame");
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "fixture timeout: DOM={}, painted={painted}",
        probe.ready.get()
    );
}
