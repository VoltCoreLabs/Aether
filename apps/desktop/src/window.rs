use browser_domain::TabId;
use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

use render_bridge::Packet;
use std::sync::Arc;

#[derive(IntoElement)]
struct WebContent(Arc<gpui::RenderImage>);
impl RenderOnce for WebContent {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        gpui::img(self.0).w(px(320.)).h(px(180.))
    }
}
struct StartPage {
    frame: Option<Arc<gpui::RenderImage>>,
    status: String,
    _stop: Option<std::sync::mpsc::Sender<()>>,
    tab: TabId,
}

impl Render for StartPage {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if self.frame.is_some() && std::env::var_os("AETHER_FRAME_TRACE").is_some() {
            window.on_next_frame(|_, _| eprintln!("WebContent presented"));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(rgb(0x121827))
            .text_color(rgb(0xc8f4eb))
            .children(self.frame.clone().map(WebContent))
            .child(self.status.clone())
            .child(div().text_size(px(48.)).child("Aether"))
            .child(div().text_sm().text_color(rgb(0xa6b5cc)).child(format!(
                "Вкладка {}   ·   Предпросмотр интерфейса",
                self.tab.get()
            )))
    }
}

pub fn run(tab: TabId) {
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(960.), px(640.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Aether");
            cx.new(|cx| StartPage::new(tab, cx))
        });
        cx.spawn(async move |cx| match open.await {
            Ok(_) => cx.update(|cx| cx.activate(true)),
            Err(error) => {
                eprintln!("Не удалось открыть окно Aether: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

impl StartPage {
    fn new(tab: TabId, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            tab,
            frame: None,
            status: String::new(),
            _stop: None,
        };
        let Some(path) = std::env::var_os("AETHER_WEBVIEW") else {
            return page;
        };
        let (tx, rx) = async_channel::bounded(2);
        let (stop, closed) = std::sync::mpsc::channel::<()>();
        page._stop = Some(stop);
        std::thread::spawn(move || {
            use std::process::{Command, Stdio};
            let Ok(mut child) = Command::new(path)
                .arg("--stream")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
            else {
                return;
            };
            let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
            std::thread::spawn(move || {
                if render_bridge::handshake(&mut reader).is_ok() {
                    while let Ok(packet) = render_bridge::read_packet(&mut reader) {
                        if tx.send_blocking(packet).is_err() {
                            break;
                        }
                    }
                }
            });
            while closed
                .recv_timeout(std::time::Duration::from_secs(1))
                .is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout)
            {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
            }
            drop(child.stdin.take());
            for _ in 0..50 {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        cx.spawn(async move |this, cx| {
            while let Ok(packet) = rx.recv().await {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(16))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        match packet {
                            Packet::Event(s) => this.status = s,
                            Packet::Frame(data) => {
                                if std::env::var_os("AETHER_FRAME_TRACE").is_some() {
                                    eprintln!("WebContent received {}", data.len());
                                }
                                let buffer = image::RgbaImage::from_raw(320, 180, data).unwrap();
                                let img = gpui::RenderImage::new(vec![image::Frame::new(buffer)]);
                                if let Some(old) = this.frame.replace(Arc::new(img)) {
                                    cx.drop_image(old, None);
                                }
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.status = "Servo disconnected".into();
                cx.notify();
            });
        })
        .detach();
        page
    }
}
