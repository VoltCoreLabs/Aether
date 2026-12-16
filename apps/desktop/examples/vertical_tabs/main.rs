//! Interactive diagnostic for the two fixed documents of local_views_gpui_fixture.
mod model;
mod pair;
mod smoke;

use aether::theme::{self, Palette, Theme};
use browser_domain::{TabId, presentation::Activation};
use gpui::{
    App, Bounds, Context, FocusHandle, KeyBinding, KeyDownEvent, Orientation, Render, RenderImage,
    Role, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size, svg,
};
use model::{Sidebar, Tabs};
use pair::Pair;
use std::{path::PathBuf, sync::Arc};

gpui::actions!(vertical_tabs, [Forward, Backward, ToggleRail, SwitchTab]);

struct Hint(&'static str, Palette);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(8.))
            .bg(rgb(self.1.surface))
            .text_color(rgb(self.1.text))
            .text_size(px(12.))
            .border_1()
            .border_color(rgb(self.1.border))
            .child(self.0)
    }
}

struct Panel {
    tabs: Tabs,
    sidebar: Sidebar,
    grab_offset: Option<gpui::Pixels>,
    focus: [FocusHandle; 2],
    toggle: FocusHandle,
    splitter: FocusHandle,
    requests: async_channel::Sender<Activation>,
    image: Option<Arc<RenderImage>>,
    disconnected: bool,
    theme: Theme,
    inter: bool,
    smoke: bool,
}

impl Panel {
    fn open(
        window: &mut Window,
        cx: &mut Context<Self>,
        sidebar: Sidebar,
        requests: async_channel::Sender<Activation>,
        frames: async_channel::Receiver<pair::Frame>,
        smoke: bool,
    ) -> Self {
        let mut tabs = Tabs::new();
        let [first, _] = tabs.order();
        let disconnected = requests.try_send(tabs.activate(first)).is_err();
        let focus = [
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        ];
        window.focus(&focus[0], cx);
        cx.spawn(async move |entity, cx| {
            while let Ok((stamp, pixels)) = frames.recv().await {
                if entity
                    .update(cx, |panel: &mut Self, cx| {
                        if panel.tabs.accept(&stamp) {
                            panel.image =
                                Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])));
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = entity.update(cx, |panel, cx| {
                panel.disconnected = true;
                panel.clear_image(cx);
                cx.notify();
            });
        })
        .detach();
        Self {
            tabs,
            sidebar,
            grab_offset: None,
            focus,
            toggle: cx.focus_handle().tab_stop(true),
            splitter: cx.focus_handle().tab_stop(true),
            requests,
            image: None,
            disconnected,
            theme: Theme::from_preference(std::env::var("AETHER_THEME").ok().as_deref()),
            inter: theme::has_inter(&cx.text_system().all_font_names()),
            smoke,
        }
    }

    fn clear_image(&mut self, cx: &mut Context<Self>) {
        if let Some(old) = self.image.take() {
            cx.drop_image(old, None);
        }
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus[index], cx);
        let id = self.tabs.order()[index];
        if self.disconnected || self.tabs.selected() == id {
            return;
        }
        self.clear_image(cx);
        // Keep only the newest queued choice; an in-flight reply may still arrive.
        let request = self.tabs.activate(id);
        self.disconnected = self.requests.force_send(request).is_err();
        cx.notify();
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.splitter.is_focused(window) {
            let selected = usize::from(self.tabs.selected() == self.tabs.order()[1]);
            window.focus(&self.focus[selected], cx);
        }
        self.grab_offset = None;
        self.sidebar.collapsed = !self.sidebar.collapsed;
        cx.notify();
    }

    fn row(
        &self,
        index: usize,
        id: TabId,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (title, icon): (_, &'static [u8]) = match id.get() {
            1 => (
                "Локальная страница A",
                include_bytes!("../../../../assets/icons/number-circle-one.svg"),
            ),
            2 => (
                "Локальная страница B",
                include_bytes!("../../../../assets/icons/number-circle-two.svg"),
            ),
            _ => unreachable!("only two fixture tabs"),
        };
        let selected = self.tabs.selected() == id;
        let height = f32::from(self.sidebar.height);
        div()
            .id(title)
            .role(Role::Tab)
            .aria_label(title)
            .aria_selected(selected)
            .track_focus(&self.focus[index])
            .cursor_pointer()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(height))
            .w_full()
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(12.))
            .border_2()
            .border_color(gpui::transparent_black())
            .text_size(px(13.))
            .line_height(px(18.))
            .when(selected, |row| {
                row.bg(rgb(colors.active)).child(
                    div()
                        .absolute()
                        .left(px(3.))
                        .w(px(3.))
                        .h(px(14.))
                        .rounded(px(1.5))
                        .bg(rgb(colors.accent)),
                )
            })
            .hover(|style| style.bg(rgb(colors.hover)))
            .active(|style| style.bg(rgb(colors.border)))
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .tooltip(move |_, cx| cx.new(|_| Hint(title, colors)).into())
            .child(
                svg()
                    .data(icon)
                    .flex_none()
                    .size(px(16.))
                    .text_color(rgb(colors.text)),
            )
            .when(!self.sidebar.collapsed, |row| {
                row.child(div().flex_1().min_w_0().truncate().child(title))
            })
            .on_click(cx.listener(move |panel, _, window, cx| panel.select(index, window, cx)))
            .on_key_down(cx.listener(move |panel, event: &KeyDownEvent, window, cx| {
                // GPUI translates Enter and Space into clicks on focused elements.
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let target = match event.keystroke.key.as_str() {
                    "up" | "down" => 1 - index,
                    "home" => 0,
                    "end" => 1,
                    _ => return,
                };
                panel.select(target, window, cx);
                cx.stop_propagation();
            }))
    }

    fn resize_handle(
        &self,
        width: u16,
        max_width: u16,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let marker = if self.grab_offset.is_some() {
            colors.accent
        } else {
            colors.border
        };
        // Use the sidebar's existing 8 px right inset, never a layer over the page.
        div()
            .id("sidebar-width")
            .role(Role::Splitter)
            .aria_orientation(Orientation::Vertical)
            .aria_label("Ширина панели вкладок")
            .aria_value(format!("{width} px"))
            .aria_numeric_value(f64::from(width))
            .aria_numeric_value_step(f64::from(Sidebar::STEP))
            .aria_min_numeric_value(f64::from(Sidebar::MIN))
            .aria_max_numeric_value(f64::from(max_width))
            .aria_keyshortcuts("ArrowLeft ArrowRight")
            .track_focus(&self.splitter)
            .rounded(px(4.))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .on_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                if !panel.splitter.is_focused(window)
                    || event.keystroke.modifiers.modified()
                    || panel.grab_offset.is_some()
                {
                    return;
                }
                let delta = match event.keystroke.key.as_str() {
                    "left" => -f32::from(Sidebar::STEP),
                    "right" => f32::from(Sidebar::STEP),
                    _ => return,
                };
                let limit = f32::from(window.viewport_size().width);
                let current = f32::from(panel.sidebar.visible_width(limit));
                panel.sidebar.resize(current + delta, limit);
                cx.stop_propagation();
                cx.notify();
            }))
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeColumn)
            .hover(|style| style.bg(rgb(colors.hover)))
            .child(div().w(px(2.)).h(px(32.)).rounded(px(1.)).bg(rgb(marker)))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |panel, event: &gpui::MouseDownEvent, window, cx| {
                    panel.grab_offset = Some(px(f32::from(width)) - event.position.x);
                    window.prevent_default();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

    fn resize_move(
        &mut self,
        event: &gpui::MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(offset) = self.grab_offset {
            if event.dragging() {
                self.sidebar.resize(
                    f32::from(event.position.x + offset),
                    f32::from(window.viewport_size().width),
                );
            } else {
                // A pointer may leave the window and return after the button was released.
                self.grab_offset = None;
            }
            cx.notify();
        }
    }

    fn resize_end(
        &mut self,
        event: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(offset) = self.grab_offset.take() {
            self.sidebar.resize(
                f32::from(event.position.x + offset),
                f32::from(window.viewport_size().width),
            );
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn rail_button(&self, colors: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let hint = if self.sidebar.collapsed {
            "Развернуть панель (Ctrl+B)"
        } else {
            "Свернуть панель (Ctrl+B)"
        };
        div()
            .id("toggle-rail")
            .role(Role::Button)
            .aria_label(hint)
            .aria_expanded(!self.sidebar.collapsed)
            .track_focus(&self.toggle)
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .size(px(40.))
            .rounded(px(10.))
            .border_2()
            .border_color(gpui::transparent_black())
            .hover(|style| style.bg(rgb(colors.hover)))
            .active(|style| style.bg(rgb(colors.active)))
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .tooltip(move |_, cx| cx.new(|_| Hint(hint, colors)).into())
            .child(
                svg()
                    .data(include_bytes!("../../../../assets/icons/sidebar-simple.svg").as_slice())
                    .size(px(18.))
                    .text_color(rgb(colors.text)),
            )
            .on_click(cx.listener(|panel, _, window, cx| {
                window.focus(&panel.toggle, cx);
                panel.toggle(window, cx);
            }))
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.palette(matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ));
        let order = self.tabs.order();
        let window_width = f32::from(window.viewport_size().width);
        let width = self.sidebar.visible_width(window_width);
        div()
            .when(self.smoke, |root| smoke::check_columns(root, width))
            .on_mouse_move(cx.listener(Self::resize_move))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(Self::resize_end))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(Self::resize_end))
            .when(self.grab_offset.is_some(), |root| {
                root.cursor(gpui::CursorStyle::ResizeColumn)
            })
            .size_full()
            .flex()
            .bg(rgb(colors.window))
            .text_color(rgb(colors.text))
            .when(self.inter, |root| root.font_family(theme::UI_FONT))
            .on_action(cx.listener(|_, _: &Forward, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &Backward, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|panel, _: &ToggleRail, window, cx| panel.toggle(window, cx)))
            .on_action(cx.listener(|panel, _: &SwitchTab, window, cx| {
                let index = usize::from(panel.tabs.selected() == panel.tabs.order()[0]);
                panel.select(index, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .relative()
                    .w(px(f32::from(width)))
                    .h_full()
                    .bg(rgb(colors.sidebar))
                    .p(px(8.))
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(self.rail_button(colors, cx))
                            .when(!self.sidebar.collapsed, |h| {
                                h.child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .child("Вкладки"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .when(self.smoke, |rows| {
                                smoke::check_rows(rows, self.sidebar.height, self.sidebar.gap)
                            })
                            .id("local-tabs")
                            .role(Role::TabList)
                            .aria_orientation(Orientation::Vertical)
                            .aria_label("Локальные вкладки")
                            .flex()
                            .flex_col()
                            .gap(px(f32::from(self.sidebar.gap)))
                            .children(
                                order
                                    .into_iter()
                                    .enumerate()
                                    .map(|(index, id)| self.row(index, id, colors, cx)),
                            ),
                    )
                    .when(!self.sidebar.collapsed, |panel| {
                        panel.child(self.resize_handle(
                            width,
                            Sidebar::limit(window_width),
                            colors,
                            cx,
                        ))
                    }),
            )
            .child(
                div().flex().flex_1().min_w_0().h_full().p(px(8.)).child(
                    div()
                        .id("local-page")
                        .role(Role::TabPanel)
                        .size_full()
                        .overflow_hidden()
                        .rounded(px(14.))
                        .bg(rgb(colors.surface))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(self.image.clone(), |view, image| {
                            view.child(
                                gpui::img(image)
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            )
                        })
                        .when(self.image.is_none(), |view| {
                            view.child(
                                div()
                                    .id("status")
                                    .role(Role::Status)
                                    .text_size(px(14.))
                                    .text_color(rgb(colors.secondary))
                                    .child(if self.disconnected {
                                        "Нет связи с локальной парой Servo"
                                    } else {
                                        "Открываем страницу…"
                                    }),
                            )
                        }),
                ),
            )
    }
}

fn main() -> std::io::Result<()> {
    let binary = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .expect("path to local_views_gpui_fixture"),
    );
    let smoke = std::env::args_os()
        .nth(2)
        .is_some_and(|arg| arg == "--smoke");
    let sidebar = Sidebar::new(
        std::env::var("AETHER_SIDEBAR_WIDTH")
            .ok()
            .and_then(|v| v.parse().ok()),
        std::env::var("AETHER_TAB_DENSITY").ok().as_deref(),
    );
    let pair = Pair::start(binary);
    let requests = pair.requests.clone();
    let frames = pair.frames.clone();
    let success = std::rc::Rc::new(std::cell::Cell::new(false));
    let finished = success.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("tab", Forward, None),
            KeyBinding::new("shift-tab", Backward, None),
            KeyBinding::new("ctrl-b", ToggleRail, None),
            KeyBinding::new("ctrl-tab", SwitchTab, None),
        ]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(840.), px(420.)),
                cx,
            ))),
            window_min_size: Some(size(
                px(f32::from(Sidebar::MIN + Sidebar::CONTENT_WIDTH)),
                px(232.),
            )),
            show: !smoke,
            focus: !smoke,
            ..Default::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            window.set_window_title("Aether • Локальные вкладки");
            cx.new(|cx| Panel::open(window, cx, sidebar, requests, frames, smoke))
        });
        cx.spawn(async move |cx| match open.await {
            Ok(handle) if smoke => {
                finished.set(smoke::run(handle.into(), cx).await);
                cx.update(|cx| cx.quit());
            }
            Ok(_) => {
                finished.set(true);
                cx.update(|cx| cx.activate(true));
            }
            Err(error) => {
                eprintln!("Could not open vertical tabs: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    pair.shutdown()?;
    if !success.get() {
        return Err(std::io::Error::other("vertical tabs did not complete"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;

    #[test]
    fn sidebar_preserves_expanded_width_and_uses_design_density() {
        for (requested, expected) in [
            (None, 256),
            (Some(0), 180),
            (Some(345), 345),
            (Some(999), 420),
        ] {
            let mut size = Sidebar::new(requested, None);
            assert_eq!(size.width(), expected);
            size.collapsed = true;
            assert_eq!(size.width(), 56);
            size.collapsed = false;
            assert_eq!(size.width(), expected);
        }
        for (density, height, gap) in [
            ("compact", 32, 2),
            ("standard", 38, 4),
            ("airy", 44, 6),
            ("?", 38, 4),
        ] {
            let size = Sidebar::new(None, Some(density));
            assert_eq!((size.height, size.gap), (height, gap));
        }
    }

    #[test]
    fn resizing_reserves_page_space_and_preserves_the_expanded_width() {
        let mut sidebar = Sidebar::new(None, None);
        sidebar.resize(500., 840.);
        assert_eq!(sidebar.width(), 420);
        assert_eq!(sidebar.visible_width(600.), 264);
        assert_eq!(sidebar.visible_width(840.), 420);
        sidebar.resize(400., 600.);
        assert_eq!(sidebar.width(), 264);
        sidebar.collapsed = true;
        sidebar.resize(180., 600.);
        assert_eq!(sidebar.width(), 56);
        sidebar.collapsed = false;
        assert_eq!(sidebar.width(), 264);
        sidebar.resize(-10., 840.);
        assert_eq!(sidebar.width(), 180);
    }

    #[test]
    fn selection_uses_domain_order_and_ignores_outdated_replies() {
        let mut tabs = Tabs::new();
        let [a, b] = tabs.order();
        let first = tabs.activate(a);
        let b_request = tabs.activate(b);
        assert_eq!(tabs.selected(), b);
        assert_eq!(tabs.order(), [a, b]);
        let current = tabs.activate(a);
        assert_eq!(tabs.selected(), a);
        assert!(!tabs.accept(&first.stamp(NonZeroU64::MIN)));
        assert!(!tabs.accept(&b_request.stamp(NonZeroU64::MIN)));
        assert!(tabs.accept(&current.stamp(NonZeroU64::MIN)));
        assert_eq!(tabs.order(), [a, b]);
    }

    #[test]
    #[ignore = "set AETHER_LOCAL_VIEWS_FIXTURE to local_views_gpui_fixture"]
    fn real_fixture_follows_the_domain_selection_and_shuts_down() {
        let pair = Pair::start(
            std::env::var_os("AETHER_LOCAL_VIEWS_FIXTURE")
                .unwrap()
                .into(),
        );
        let mut tabs = Tabs::new();
        let [a, b] = tabs.order();
        for (id, expected) in [
            (a, [64, 160, 64, 255]),
            (b, [136, 70, 136, 255]),
            (a, [64, 160, 64, 255]),
        ] {
            pair.requests.try_send(tabs.activate(id)).unwrap();
            let (stamp, pixels) = pair.frames.recv_blocking().unwrap();
            assert!(tabs.accept(&stamp));
            assert_eq!(stamp.activation().binding().tab(), tabs.selected());
            assert_eq!(pixels.get_pixel(160, 90).0, expected);
        }
        pair.shutdown().unwrap();
    }
}
