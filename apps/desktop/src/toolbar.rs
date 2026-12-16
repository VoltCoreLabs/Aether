//! Navigation controls for the native GPUI window.

use super::{StartPage, density::ToolbarMetrics};
use aether::theme::Palette;
use gpui::{App, Context, Render, Role, Window, div, prelude::*, px, rgb, svg};
use render_bridge::control::Control;
use std::time::Duration;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Back,
    Forward,
    Reload,
    Close,
    Restore,
}

impl Action {
    fn id(self) -> &'static str {
        match self {
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Reload => "reload",
            Self::Close => "close-tab",
            Self::Restore => "restore-tab",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Back => "Назад",
            Self::Forward => "Вперёд",
            Self::Reload => "Обновить страницу",
            Self::Close => "Закрыть вкладку",
            Self::Restore => "Восстановить закрытую вкладку",
        }
    }

    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Back => include_bytes!("../../../assets/icons/arrow-left.svg"),
            Self::Forward => include_bytes!("../../../assets/icons/arrow-right.svg"),
            Self::Reload => include_bytes!("../../../assets/icons/arrow-clockwise.svg"),
            Self::Close => include_bytes!("../../../assets/icons/x.svg"),
            Self::Restore => include_bytes!("../../../assets/icons/arrow-u-up-left.svg"),
        }
    }

    fn inactive_hint(self, closed: bool) -> Option<&'static str> {
        match (self, closed) {
            (Self::Back, true) => Some("Назад: вкладка закрыта"),
            (Self::Forward, true) => Some("Вперёд: вкладка закрыта"),
            (Self::Reload, true) => Some("Обновить страницу нельзя: вкладка закрыта"),
            _ => None,
        }
    }

    fn icon(self, color: u32, metrics: ToolbarMetrics) -> gpui::Stateful<gpui::Div> {
        div()
            .id(self.id())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(metrics.button))
            .rounded(px(10.))
            .border_2()
            .border_color(gpui::transparent_black())
            .child(
                svg()
                    .data(self.bytes())
                    .size(px(metrics.icon))
                    .text_color(rgb(color)),
            )
    }

    pub(super) fn navigation_button(
        self,
        closed: bool,
        metrics: ToolbarMetrics,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> gpui::Stateful<gpui::Div> {
        if let Some(hint) = self.inactive_hint(closed) {
            // Keep the toolbar layout stable without exposing a focusable action.
            return self
                .icon(colors.secondary, metrics)
                .role(Role::Image)
                .aria_label(hint)
                .cursor_not_allowed()
                .tooltip(move |_, cx| cx.new(|_| Hint(hint, colors)).into());
        }
        self.button(metrics, colors, cx)
    }

    pub(super) fn button(
        self,
        metrics: ToolbarMetrics,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> gpui::Stateful<gpui::Div> {
        self.icon(colors.text, metrics)
            .role(Role::Button)
            .aria_label(self.label())
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .hover(|style| style.bg(rgb(colors.hover)))
            .active(|style| style.bg(rgb(colors.active)))
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .tooltip(move |_, cx| cx.new(|_| Hint(self.label(), colors)).into())
            .on_click(cx.listener(move |page, _, window, cx| match self {
                // An event from the previous frame may arrive after closing.
                _ if self.inactive_hint(page.closed).is_some() => {}
                Self::Back => page.send(Control::Back),
                Self::Forward => page.send(Control::Forward),
                Self::Reload => page.send(Control::Reload),
                Self::Close => {
                    page.close_tab(cx);
                    if page.closed {
                        window.focus(&page.address_focus, cx);
                    }
                }
                Self::Restore => {
                    page.restore_tab(cx);
                    if !page.closed && page.frame.is_some() {
                        window.focus(&page.focus, cx);
                    }
                }
            }))
    }
}

pub(super) fn zoom_reset(
    percent: u16,
    focus: &gpui::FocusHandle,
    colors: Palette,
    cx: &mut Context<StartPage>,
) -> impl IntoElement + use<> {
    let hint = if cfg!(target_os = "macos") {
        "Сбросить масштаб до 100% (⌘0)"
    } else {
        "Сбросить масштаб до 100% (Ctrl+0)"
    };
    div()
        .id("page-zoom")
        .role(Role::Button)
        .aria_label(format!("Масштаб страницы {percent}%. Сбросить до 100%"))
        .track_focus(focus)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(32.))
        .px(px(8.))
        .rounded(px(10.))
        .border_2()
        .border_color(gpui::transparent_black())
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(colors.text))
        .bg(rgb(colors.surface))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(colors.hover)))
        .active(|style| style.bg(rgb(colors.active)))
        .focus_visible(|style| style.border_color(rgb(colors.accent)))
        .tooltip(move |_, cx| cx.new(|_| Hint(hint, colors)).into())
        .on_click(cx.listener(|page, _, window, cx| page.change_zoom(0, window, cx)))
        .child(format!("{percent}%"))
}

struct Hint(&'static str, Palette);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(8.))
            .bg(rgb(self.1.surface))
            .border_1()
            .border_color(rgb(self.1.border))
            .text_color(rgb(self.1.text))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(self.0)
    }
}

const LOADING: &[u8] = include_bytes!("../../../assets/icons/spinner-gap.svg");

pub(super) fn reduce_motion(platform: bool, value: Option<&str>) -> bool {
    platform || value == Some("1")
}

pub(super) fn initialize_motion(cx: &mut App) {
    let motion = reduce_motion(
        cx.reduce_motion(),
        std::env::var("AETHER_REDUCE_MOTION").ok().as_deref(),
    );
    cx.set_reduce_motion(motion);

    // Keep an explicit user preference, and do not delay opening the window.
    #[cfg(target_os = "linux")]
    if !motion {
        cx.spawn(async move |cx| {
            if let Ok(settings) = ashpd::desktop::settings::Settings::new().await
                && portal_reduced_motion(settings.reduced_motion().await.ok())
            {
                cx.update(|app| app.set_reduce_motion(true));
            }
        })
        .detach();
    }
}

#[cfg(target_os = "linux")]
fn portal_reduced_motion(value: Option<ashpd::desktop::settings::ReducedMotion>) -> bool {
    value == Some(ashpd::desktop::settings::ReducedMotion::ReducedMotion)
}

pub(super) fn loading_indicator(colors: Palette) -> impl IntoElement {
    // GPUI's retained SVG animation becomes static when App::reduce_motion is set.
    svg()
        .size(px(16.))
        .flex_none()
        .data(LOADING)
        .text_color(rgb(colors.secondary))
        .with_timed_transformation(
            gpui::TimedTransformation::rotation(
                Duration::from_secs(1),
                gpui::Transformation::default(),
            )
            .with_max_fps(30.),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn only_navigation_loses_its_actions_when_the_tab_closes() {
        for action in [Action::Back, Action::Forward, Action::Reload] {
            assert_eq!(action.inactive_hint(false), None);
            let reason = action
                .inactive_hint(true)
                .expect("explain the inactive icon");
            assert!(reason.contains(action.label()));
            assert!(reason.contains("вкладка закрыта"));
        }
        assert_eq!(Action::Close.inactive_hint(false), None);
        assert_eq!(Action::Restore.inactive_hint(true), None);
    }

    #[test]
    fn embedded_icons_rasterize_at_standard_and_double_scale() {
        let renderer = gpui::SvgRenderer::new(Arc::new(()));
        for bytes in [
            Action::Back,
            Action::Forward,
            Action::Reload,
            Action::Close,
            Action::Restore,
        ]
        .map(Action::bytes)
        .into_iter()
        .chain([LOADING])
        {
            for edge in [18, 36] {
                let pixels = gpui::DevicePixels(edge);
                let parsed = renderer.parse_svg(bytes).unwrap();
                let image = renderer
                    .render_parsed(
                        &parsed,
                        gpui::SvgSize::ExactSize(gpui::size(pixels, pixels)),
                    )
                    .unwrap();
                let bytes = image.as_bytes(0).unwrap();
                assert_eq!(bytes.len(), (edge * edge * 4) as usize);
                assert!(bytes.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0));
                assert!(bytes.as_chunks::<4>().0.iter().any(|pixel| pixel[3] == 0));
            }
        }
    }

    #[test]
    fn toolbar_actions_have_names_and_stable_unique_ids() {
        let mut ids = std::collections::BTreeSet::new();
        for action in [
            Action::Back,
            Action::Forward,
            Action::Reload,
            Action::Close,
            Action::Restore,
        ] {
            assert!(ids.insert(action.id()));
            assert!(!action.label().is_empty());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn portal_motion_falls_back_when_the_setting_is_unavailable() {
        use ashpd::desktop::settings::ReducedMotion;
        assert!(portal_reduced_motion(Some(ReducedMotion::ReducedMotion)));
        assert!(!portal_reduced_motion(Some(ReducedMotion::NoPreference)));
        assert!(!portal_reduced_motion(None));
    }

    #[test]
    fn explicit_reduced_motion_preserves_system_request() {
        assert!(reduce_motion(true, None));
        assert!(reduce_motion(true, Some("0")));
        assert!(reduce_motion(false, Some("1")));
        assert!(!reduce_motion(false, None));
        assert!(!reduce_motion(false, Some("0")));
    }
}
