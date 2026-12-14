use gpui::{
    App, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use std::cell::Cell;
use std::rc::Rc;

struct Smoke(Rc<Cell<bool>>);

impl Render for Smoke {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rendered = self.0.clone();
        window.on_next_frame(move |window, _| {
            rendered.set(true);
            window.remove_window();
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
    let closed = Rc::new(Cell::new(false));
    let flag = rendered.clone();
    let closed_flag = closed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(move |cx, _| {
            closed_flag.set(true);
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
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
    assert!(closed.get(), "GPUI stopped before the window closed");
    println!("Aether: GPUI rendered a frame and closed the window cleanly");
}
