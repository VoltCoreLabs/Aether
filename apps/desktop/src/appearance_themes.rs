//! Session-local theme for the chrome of one ordinary window; never the rendered page.
use super::{Palette, StartPage, Theme, appearance};
use gpui::{
    App, Context, FocusHandle, KeyDownEvent, Modifiers, Role, Toggled, Window, div, prelude::*, px,
    rgb,
};
use std::rc::Rc;

const OPTIONS: [(Theme, &str, &str); 5] = [
    (Theme::System, "theme-system", "Системная"),
    (Theme::Light, "theme-light", "Светлая"),
    (
        Theme::LightLavender,
        "theme-light-lavender",
        "Светлая лавандовая",
    ),
    (Theme::Dark, "theme-graphite", "Тёмная графитовая"),
    (
        Theme::DarkLavender,
        "theme-dark-lavender",
        "Тёмная лавандовая",
    ),
];

pub(super) struct WindowThemes {
    pub(super) trigger: FocusHandle,
    back: FocusHandle,
    options: [FocusHandle; OPTIONS.len()],
    opening: Option<Rc<()>>,
}

impl WindowThemes {
    pub(super) fn new(cx: &App) -> Self {
        Self {
            trigger: cx.focus_handle().tab_stop(true),
            back: cx.focus_handle().tab_stop(true),
            options: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            opening: None,
        }
    }

    fn index(theme: Theme) -> usize {
        OPTIONS
            .iter()
            .position(|(mode, _, _)| *mode == theme)
            .expect("all supported chrome palettes")
    }

    pub(super) fn choice(&self, theme: Theme) -> &FocusHandle {
        &self.options[Self::index(theme)]
    }
    pub(super) fn is_open(&self) -> bool {
        self.opening.is_some()
    }
    pub(super) fn retire(&mut self) {
        self.opening = None;
    }
    pub(super) fn owns_focus(&self, window: &Window) -> bool {
        self.trigger.is_focused(window)
            || self.back.is_focused(window)
            || self.options.iter().any(|f| f.is_focused(window))
    }

    pub(super) fn trigger(
        &self,
        current: Theme,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> impl IntoElement + use<> {
        let label = format!("Тема окна: {}", OPTIONS[Self::index(current)].2);
        appearance::control("appearance-theme", label.clone(), &self.trigger, colors)
            .on_click(cx.listener(|page, _, window, cx| {
                if page.appearance.expanded && !page.appearance.themes.is_open() {
                    page.appearance.sidebar.invalidate();
                    page.appearance.themes.opening = Some(Rc::new(()));
                    window.focus(page.appearance.themes.choice(page.theme), cx);
                    cx.notify();
                }
            }))
            .child(label)
    }

    fn current(page: &StartPage, opening: &Rc<()>) -> bool {
        page.appearance.expanded
            && page
                .appearance
                .themes
                .opening
                .as_ref()
                .is_some_and(|active| Rc::ptr_eq(active, opening))
    }

    fn choose(
        page: &mut StartPage,
        opening: &Rc<()>,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<StartPage>,
    ) {
        if Self::current(page, opening) {
            // Normal render resolves System from this window's platform appearance.
            // No host command, OS preference, profile write, or CSS injection.
            page.theme = theme;
            appearance::ToolbarAppearance::close(page, window, cx);
        }
    }

    fn move_focus(
        page: &mut StartPage,
        key: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<StartPage>,
    ) {
        if !page.appearance.expanded
            || !page.appearance.themes.is_open()
            || key.keystroke.modifiers != Modifiers::default()
        {
            return;
        }
        let modes = &page.appearance.themes.options;
        let Some(index) = modes.iter().position(|focus| focus.is_focused(window)) else {
            return;
        };
        let next = match key.keystroke.key.as_str() {
            "home" => 0,
            "end" => modes.len() - 1,
            "left" | "up" => (index + modes.len() - 1) % modes.len(),
            "right" | "down" => (index + 1) % modes.len(),
            _ => return,
        };
        window.prevent_default();
        cx.stop_propagation();
        window.focus(&modes[next], cx);
    }

    pub(super) fn panel(
        &self,
        current: Theme,
        system_dark: bool,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> impl IntoElement + use<> {
        let opening = self.opening.as_ref().expect("visible chooser").clone();
        let options = OPTIONS
            .into_iter()
            .zip(&self.options)
            .map(|((mode, id, label), focus)| {
                let selected = current == mode;
                let swatch = mode.palette(system_dark);
                let owner = opening.clone();
                appearance::control(id, label, focus, colors)
                    .aria_toggled(if selected {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(selected, |row| row.bg(rgb(colors.active)))
                    .on_click(cx.listener(move |page, _, window, cx| {
                        Self::choose(page, &owner, mode, window, cx)
                    }))
                    .child(
                        div()
                            .size(px(16.))
                            .flex_none()
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(swatch.border))
                            .bg(rgb(swatch.surface))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(px(7.)).rounded(px(4.)).bg(rgb(swatch.accent))),
                    )
                    .child(label)
                    .when(selected, |row| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(colors.secondary))
                                .child("Выбрано"),
                        )
                    })
            })
            .collect::<Vec<_>>();
        let owner = opening;
        let back = appearance::control("theme-back", "Назад к настройкам вида", &self.back, colors)
            .on_click(cx.listener(move |page, _, window, cx| {
                if Self::current(page, &owner) {
                    page.appearance.themes.retire();
                    window.focus(&page.appearance.themes.trigger, cx);
                    cx.notify();
                }
            }))
            .child("Назад");
        div()
            .id("window-theme-options")
            .role(Role::Group)
            .aria_label("Тема этого окна на текущий сеанс")
            .on_key_down(cx.listener(Self::move_focus))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child("Тема окна · на этот сеанс")
            .child(
                div()
                    .id("window-theme-scroll")
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .children(options)
                    .child(back),
            )
    }
}
