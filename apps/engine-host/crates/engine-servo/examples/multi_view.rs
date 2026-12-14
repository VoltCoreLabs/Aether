use servo::{
    DeviceIntPoint, DeviceIntRect, RenderingContext, SoftwareRenderingContext, WebView,
    WebViewBuilder, WebViewDelegate,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Probe {
    ready: Cell<bool>,
}
impl WebViewDelegate for Probe {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.ready.set(true);
    }
}

fn main() {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("TLS");
    let servo = servo::ServoBuilder::default().build();
    for count in [2, 4] {
        let mut views = Vec::new();
        for i in 0..count {
            let surface = Rc::new(SoftwareRenderingContext::new((320u32, 180u32).into()).unwrap());
            surface.make_current().unwrap();
            let probe = Rc::new(Probe::default());
            let red = 40 + i * 40;
            let url = format!("data:text/html,<style>body{{background:rgb({red},20,60)}}</style>");
            let view = WebViewBuilder::new(&servo, surface.clone())
                .url(url.parse().unwrap())
                .delegate(probe.clone())
                .build();
            view.show();
            views.push((view, surface, probe, red));
        }
        for active in 0..views.len() {
            select(&views, active);
            let (view, surface, probe, red) = &views[active];
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                assert!(Instant::now() < deadline, "timeout on view {active}");
                servo.spin_event_loop();
                if probe.ready.replace(false) {
                    surface.make_current().unwrap();
                    view.paint();
                    let rect =
                        DeviceIntRect::new(DeviceIntPoint::origin(), DeviceIntPoint::new(320, 180));
                    let frame = surface.read_to_image(rect).unwrap();
                    surface.present();
                    if frame.get_pixel(160, 90).0 == [*red, 20, 60, 255] {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            for (index, (other, ..)) in views.iter().enumerate() {
                assert_eq!(other.focused(), index == active);
            }
            println!("views={count} focused={active} red={red}");
        }
        drop(views);
        servo.spin_event_loop();
    }
}
type Slot = (WebView, Rc<SoftwareRenderingContext>, Rc<Probe>, u8);
fn select(views: &[Slot], active: usize) {
    for (index, (view, ..)) in views.iter().enumerate() {
        if index != active {
            view.set_focused(false);
            view.hide();
        }
    }
    let view = &views[active].0;
    view.show();
    view.set_focused(true);
}
