use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use std::cell::Cell;
use std::rc::Rc;

struct Smoke(Rc<Cell<bool>>);

impl Render for Smoke {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rendered = self.0.clone();
        window.on_next_frame(move |_, cx| {
            rendered.set(true);
            cx.quit();
        });
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x121827))
            .text_color(rgb(0xc8f4eb))
            .text_xl()
            .child("Aether")
    }
}

fn main() {
    let rendered = Rc::new(Cell::new(false));
    let flag = rendered.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(640.), px(400.)),
                cx,
            ))),
            ..Default::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Aether | GPUI smoke");
            cx.new(|_| Smoke(flag))
        });
        cx.spawn(async move |cx| {
            if let Err(error) = open.await {
                eprintln!("Opening GPUI window failed: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
    assert!(rendered.get(), "GPUI stopped before the next frame");
    println!("Aether: GPUI render and next-frame callback completed");
}
