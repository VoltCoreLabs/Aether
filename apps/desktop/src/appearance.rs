//! The in-window appearance controls: real density profiles and session-local chrome themes.

use super::{
    PreviewSide, StartPage, Theme,
    appearance_sidebar::WindowSidebar,
    appearance_themes::WindowThemes,
    density::{ToolbarDensity, ToolbarMetrics},
};
use aether::theme::Palette;
use gpui::{
    App, Context, FocusHandle, KeyDownEvent, Role, Toggled, Window, div, prelude::*, px, rgb,
};

const OPTIONS: [(&str, &str, ToolbarDensity); 3] = [
    ("appearance-compact", "Компактная", ToolbarDensity::Compact),
    (
        "appearance-standard",
        "Стандартная",
        ToolbarDensity::Standard,
    ),
    ("appearance-airy", "Свободная", ToolbarDensity::Airy),
];

fn requests_outside_dismissal(
    expanded: bool,
    palette_open: bool,
    appearance_focused: bool,
    plain_escape: bool,
) -> bool {
    expanded && !palette_open && !appearance_focused && plain_escape
}

pub(super) fn control(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    focus: &FocusHandle,
    colors: Palette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .track_focus(focus)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .min_h(px(40.))
        .px(px(8.))
        .rounded(px(10.))
        .border_2()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .hover(|style| style.bg(rgb(colors.hover)))
        .active(|style| style.bg(rgb(colors.active)))
        .focus_visible(|style| style.border_color(rgb(colors.accent)))
}

pub(super) struct ToolbarAppearance {
    pub(super) expanded: bool,
    pub(super) trigger: FocusHandle,
    options: [FocusHandle; OPTIONS.len()],
    pub(super) themes: WindowThemes,
    pub(super) sidebar: WindowSidebar,
}

impl ToolbarAppearance {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            expanded: false,
            trigger: cx.focus_handle().tab_stop(true),
            options: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            themes: WindowThemes::new(cx),
            sidebar: WindowSidebar::new(cx),
        }
    }

    pub(super) fn density_focus(&self, current: ToolbarDensity) -> &FocusHandle {
        OPTIONS
            .iter()
            .zip(&self.options)
            .find_map(|((_, _, density), focus)| (*density == current).then_some(focus))
            .unwrap_or(&self.trigger)
    }

    fn opening_focus(&self, current: ToolbarDensity, keyboard: bool) -> &FocusHandle {
        if keyboard {
            self.density_focus(current)
        } else {
            &self.trigger
        }
    }

    pub(super) fn button(
        &self,
        metrics: ToolbarMetrics,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> impl IntoElement + use<> {
        div()
            .id("appearance-toggle")
            .role(Role::Button)
            .aria_label("Настройки вида")
            .aria_expanded(self.expanded)
            .track_focus(&self.trigger)
            .size(px(metrics.button))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .border_2()
            .border_color(gpui::transparent_black())
            .text_size(px(12.))
            .cursor_pointer()
            .when(self.expanded, |button| button.bg(rgb(colors.active)))
            .hover(|style| style.bg(rgb(colors.hover)))
            .active(|style| style.bg(rgb(colors.active)))
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .on_key_down(cx.listener(Self::on_escape))
            .on_click(cx.listener(|page, event: &gpui::ClickEvent, window, cx| {
                if page.appearance.expanded {
                    Self::close(page, window, cx);
                } else {
                    page.appearance.expanded = true;
                    let focus = page
                        .appearance
                        .opening_focus(page.toolbar_density, event.is_keyboard());
                    window.focus(focus, cx);
                    cx.notify();
                }
            }))
            .child("Вид")
    }

    pub(super) fn panel(
        &self,
        current: ToolbarDensity,
        theme: Theme,
        system_dark: bool,
        sidebar: Option<PreviewSide>,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> impl IntoElement + use<> {
        let options: Vec<_> = OPTIONS
            .into_iter()
            .zip(&self.options)
            .map(|((id, label, density), focus)| {
                let selected = density == current;
                control(id, label, focus, colors)
                    .aria_toggled(if selected {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(selected, |row| row.bg(rgb(colors.active)))
                    .on_click(cx.listener(move |page, _, window, cx| {
                        if page.appearance.expanded && !page.appearance.themes.is_open() {
                            page.toolbar_density = density;
                            Self::close(page, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .size(px(8.))
                            .rounded(px(4.))
                            .when(selected, |dot| dot.bg(rgb(colors.text))),
                    )
                    .child(label)
            })
            .collect();

        let panel = div()
            .id("appearance-panel")
            .role(Role::Group)
            .aria_label("Настройки вида")
            .flex_none()
            .flex()
            .flex_col()
            .mx(px(8.))
            .mb(px(4.))
            .p(px(8.))
            .gap(px(4.))
            .text_size(px(13.))
            .rounded(px(16.))
            .border_1()
            .border_color(rgb(colors.border))
            .bg(rgb(colors.surface))
            .on_key_down(cx.listener(Self::on_escape));
        if self.themes.is_open() {
            return panel.child(self.themes.panel(theme, system_dark, colors, cx));
        }
        panel
            .child("Плотность панели навигации")
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .children(options)
                    .child(self.themes.trigger(theme, colors, cx)),
            )
            .when_some(sidebar, |panel, side| {
                panel.child(div().flex().child(self.sidebar.control(side, colors, cx)))
            })
    }

    pub(super) fn dismiss_outside_key(
        page: &mut StartPage,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<StartPage>,
    ) {
        let appearance = &page.appearance;
        let own_focus = appearance.trigger.is_focused(window)
            || appearance.themes.owns_focus(window)
            || appearance.sidebar.focus.is_focused(window)
            || appearance
                .options
                .iter()
                .any(|focus| focus.is_focused(window));
        let plain_escape = event.keystroke.key == "escape"
            && event.keystroke.modifiers == gpui::Modifiers::default()
            && !event.is_held
            && !event.prefer_character_input;
        if requests_outside_dismissal(
            appearance.expanded,
            page.command_palette.is_open(),
            own_focus,
            plain_escape,
        ) {
            // Nonmodal: dismiss without taking focus or consuming the focused
            // control's Escape (for example, canceling an address draft).
            page.appearance.retire();
            cx.notify();
        }
    }

    fn on_escape(
        page: &mut StartPage,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<StartPage>,
    ) {
        if page.appearance.expanded
            && event.keystroke.key == "escape"
            && event.keystroke.modifiers == gpui::Modifiers::default()
        {
            Self::close(page, window, cx);
            cx.stop_propagation();
        }
    }

    fn retire(&mut self) {
        self.expanded = false;
        self.themes.retire();
        self.sidebar.invalidate();
    }

    pub(super) fn close(page: &mut StartPage, window: &mut Window, cx: &mut Context<StartPage>) {
        page.appearance.retire();
        window.focus(&page.appearance.trigger, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod dismissal_tests {
    use super::requests_outside_dismissal;

    #[test]
    fn only_plain_outside_escape_can_dismiss_an_open_nonmodal_appearance_panel() {
        assert!(requests_outside_dismissal(true, false, false, true));
        assert!(!requests_outside_dismissal(false, false, false, true));
        assert!(!requests_outside_dismissal(true, true, false, true));
        assert!(!requests_outside_dismissal(true, false, true, true));
        assert!(!requests_outside_dismissal(true, false, false, false));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use gpui::{
        AppContext, Bounds, KeyUpEvent, Keystroke, PlatformInput, WindowBounds, WindowOptions,
        point, size,
    };
    use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

    fn send(key: &'static str, window: &mut Window, cx: &mut App) {
        let keystroke = Keystroke::parse(key).unwrap();
        window.dispatch_keystroke(keystroke.clone(), cx);
        window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke }), cx);
        window.refresh();
        window.draw(cx).clear(cx);
    }

    #[test]
    #[ignore = "requires a compatible local Servo host and an isolated Linux environment"]
    fn headless_appearance_changes_geometry_by_keyboard() {
        let host = PathBuf::from(std::env::var_os("AETHER_ENGINE_HOST").expect("local host path"));
        assert!(host.is_file());
        let passed = Rc::new(Cell::new(false));
        let done = passed.clone();
        gpui_platform::headless().run(move |cx: &mut App| {
            super::super::bind_chrome_keys(cx);
            cx.set_reduce_motion(true);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(640.), px(480.)),
                ))),
                ..Default::default()
            };
            let open = cx.open_window(options, move |window, cx| {
                cx.new(|cx| {
                    StartPage::new(browser_domain::TabId::new(1).unwrap(), host, window, cx)
                })
            });
            cx.spawn(async move |cx| {
                let handle = open.await.expect("headless GPUI window");
                let page = handle.entity(cx).expect("desktop root");
                // The headless backend has no compositor frame clock; draw explicitly.
                for _ in 0..160 {
                    let ready = cx
                        .update_window(handle.into(), |_, window, cx| {
                            window.draw(cx).clear(cx);
                            page.read(cx).frame.is_some()
                                && page.read(cx).bounds.get().size.width > px(0.)
                        })
                        .expect("headless GPUI window");
                    if ready {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(25))
                        .await;
                }
                cx.update_window(handle.into(), |_, window, cx| {
                    let geometry = |height, cx: &App| {
                        let tab = page.read(cx);
                        assert!(!tab.appearance.expanded);
                        assert!(!tab.closed && tab.frame.is_some());
                        assert_eq!(tab.bounds.get().origin.y, px(height + tab.viewport.inset));
                    };
                    geometry(52., cx);
                    let url = page.read(cx).address.clone();
                    assert!(page.read(cx).address_focus.is_focused(window));
                    for key in ["tab", "tab"] {
                        send(key, window, cx);
                    }
                    assert!(page.read(cx).appearance.trigger.is_focused(window));

                    send("enter", window, cx);
                    assert!(page.read(cx).appearance.expanded);
                    assert!(page.read(cx).appearance.options[1].is_focused(window));
                    assert_eq!(page.read(cx).toolbar_density, ToolbarDensity::Standard);
                    send("shift-tab", window, cx);
                    assert!(page.read(cx).appearance.options[0].is_focused(window));
                    send("space", window, cx);
                    geometry(44., cx);
                    assert!(page.read(cx).appearance.trigger.is_focused(window));

                    send("space", window, cx);
                    assert!(page.read(cx).appearance.expanded);
                    assert!(page.read(cx).appearance.options[0].is_focused(window));
                    for key in ["tab", "tab"] {
                        send(key, window, cx);
                    }
                    assert!(page.read(cx).appearance.options[2].is_focused(window));
                    send("enter", window, cx);
                    geometry(60., cx);
                    assert!(page.read(cx).appearance.trigger.is_focused(window));

                    send("enter", window, cx);
                    assert!(page.read(cx).appearance.options[2].is_focused(window));
                    send("escape", window, cx);
                    geometry(60., cx);
                    assert!(page.read(cx).appearance.trigger.is_focused(window));
                    assert_eq!(page.read(cx).address, url);

                    send("shift-tab", window, cx);
                    send("shift-tab", window, cx);
                    assert!(page.read(cx).address_focus.is_focused(window));
                    send("escape", window, cx);
                    assert!(page.read(cx).focus.is_focused(window));
                    done.set(true);
                    window.remove_window();
                })
                .expect("appearance controls");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
        assert!(passed.get());
    }
}
