use browser_domain::TabId;
use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};

struct StartPage {
    tab: TabId,
}

impl Render for StartPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(rgb(0x121827))
            .text_color(rgb(0xc8f4eb))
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
            cx.new(|_| StartPage { tab })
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
