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
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--resize")) {
        resize_probe(&servo);
        return;
    }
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

type SurfaceSize = (u32, u32);

fn resize_probe(servo: &servo::Servo) {
    const A: SurfaceSize = (320, 180);
    const B: SurfaceSize = (384, 216);
    const GROWN: SurfaceSize = (432, 256);

    let views = [measured_view(servo, A, 40), measured_view(servo, B, 120)];
    select(&views, 0);
    check_viewport(servo, &views, 0, [A, B], 40);
    select(&views, 1);
    check_viewport(servo, &views, 1, [A, B], 120);

    select(&views, 0);
    assert!(!views[1].0.focused());
    views[0].0.resize(GROWN.into());
    check_viewport(servo, &views, 0, [GROWN, B], 80);
    assert_eq!(views[1].0.page_title().as_deref(), Some("384x216"));

    select(&views, 1);
    check_viewport(servo, &views, 1, [GROWN, B], 120);
    select(&views, 0);
    check_viewport(servo, &views, 0, [GROWN, B], 80);

    drop(views);
    servo.spin_event_loop();
}

fn measured_view(servo: &servo::Servo, size: SurfaceSize, red: u8) -> Slot {
    let surface = Rc::new(SoftwareRenderingContext::new(size.into()).unwrap());
    surface.make_current().unwrap();
    let probe = Rc::new(Probe::default());
    // Changing the paint color at 400px verifies that the new CSS viewport is
    // rendered, not just that the embedder allocated a larger surface.
    let html = format!(
        r#"<!doctype html><style>
        body {{ margin: 0; background: rgb({red},20,60) }}
        @media (min-width: 400px) {{ body {{ background: rgb({},20,60) }} }}
        </style><script>
        function report() {{ document.title = innerWidth + "x" + innerHeight; }}
        addEventListener("resize", report);
        report();
        </script>"#,
        red + 40
    );
    let encoded = url::form_urlencoded::byte_serialize(html.as_bytes())
        .collect::<String>()
        .replace('+', "%20");
    let url = format!("data:text/html;charset=utf-8,{encoded}");
    let view = WebViewBuilder::new(servo, surface.clone())
        .url(url.parse().unwrap())
        .delegate(probe.clone())
        .build();
    (view, surface, probe, red)
}

fn check_viewport(
    servo: &servo::Servo,
    views: &[Slot; 2],
    active: usize,
    sizes: [SurfaceSize; 2],
    red: u8,
) {
    let (width, height) = sizes[active];
    let (view, surface, probe, _) = &views[active];
    let title = format!("{width}x{height}");
    let rect = DeviceIntRect::new(
        DeviceIntPoint::origin(),
        DeviceIntPoint::new(width as i32, height as i32),
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut repaint = true;
    loop {
        assert!(
            Instant::now() < deadline,
            "view {active}: expected {title} and red={red}, got title {:?}",
            view.page_title()
        );
        servo.spin_event_loop();
        repaint |= probe.ready.replace(false);
        if repaint && view.page_title().as_deref() == Some(title.as_str()) {
            repaint = false;
            surface.make_current().unwrap();
            view.paint();
            let frame = surface.read_to_image(rect).unwrap();
            surface.present();
            if frame.get_pixel(width / 2, height / 2).0 == [red, 20, 60, 255] {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    for (index, ((other, surface, ..), expected)) in views.iter().zip(sizes).enumerate() {
        let size = surface.size2d();
        assert_eq!((size.width, size.height), expected, "surface {index}");
        assert_eq!(other.focused(), index == active, "focus {index}");
    }
    println!("resize: focused={active} viewport={title} red={red}");
}
