//! Navigation controls for the native GPUI window.

use super::{
    Binding, HistoryAvailability, StartPage, StreamRoute, density::ToolbarMetrics,
    retained_tab::RestoreOffer,
};
use aether::theme::Palette;
use gpui::{App, Context, Render, Role, Window, div, prelude::*, px, rgb, svg};
use render_bridge::control::Control;
use std::time::Duration;

#[path = "motion.rs"]
pub(super) mod motion;
#[path = "toolbar_navigation.rs"]
mod navigation;

pub(super) use navigation::Action;
use navigation::NavigationState;

pub(super) struct RestoreContext {
    pub(super) occurrence: RestoreOffer,
    pub(super) route: StreamRoute,
}

// Installed only by the owned toolbar example. This passively observes an
// activation after the existing Restore action has successfully run.
type RestoreIconCallback = dyn Fn(&gpui::ClickEvent, &Window, &App);
pub(super) struct RestoreIconProbe(pub(super) std::rc::Rc<RestoreIconCallback>);
impl gpui::Global for RestoreIconProbe {}

#[derive(Clone, Copy)]
pub(super) struct ShortcutContext {
    closed: bool,
    binding: Option<Binding>,
    has_frame: bool,
    web_focused: bool,
    ae01_controls: bool,
    history: HistoryAvailability,
}

impl ShortcutContext {
    pub(super) fn for_page(page: &StartPage, window: &Window) -> Self {
        Self {
            closed: page.closed,
            binding: page
                .registry
                .for_tab(page.tab)
                .filter(|_| page.input.is_some()),
            has_frame: page.frame.is_some(),
            web_focused: page.focus.is_focused(window),
            ae01_controls: page.engine_host.is_some(),
            history: page.history,
        }
    }

    fn navigation_state(self) -> NavigationState {
        NavigationState::from_view(self.closed, self.binding.is_some(), self.has_frame)
    }
}

impl Action {
    fn shortcuts(self, context: ShortcutContext) -> Option<&'static str> {
        if !context.ae01_controls || !cfg!(any(target_os = "windows", target_os = "linux")) {
            return None;
        }
        let ready = context.navigation_state() == NavigationState::Ready;
        match self {
            // Alt+arrows are handled by WebContent, not by the address field.
            Self::Back
                if ready && context.web_focused && context.history.allows(&Control::Back) =>
            {
                Some("Alt+ArrowLeft")
            }
            Self::Forward
                if ready && context.web_focused && context.history.allows(&Control::Forward) =>
            {
                Some("Alt+ArrowRight")
            }
            Self::Reload if ready => Some("Control+R F5"),
            Self::Close if !context.closed => Some("Control+W"),
            Self::Restore if context.closed && context.binding.is_some() => Some("Control+Shift+T"),
            _ => None,
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Reload => "reload",
            Self::Close => "close-tab",
            Self::Restore => "restore-tab",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Back => "Назад",
            Self::Forward => "Вперёд",
            Self::Reload => "Обновить страницу",
            Self::Close => "Закрыть вкладку",
            Self::Restore => "Восстановить закрытую вкладку",
        }
    }

    pub(super) fn bytes(self) -> &'static [u8] {
        match self {
            Self::Back => include_bytes!("../../../assets/icons/arrow-left.svg"),
            Self::Forward => include_bytes!("../../../assets/icons/arrow-right.svg"),
            Self::Reload => include_bytes!("../../../assets/icons/arrow-clockwise.svg"),
            Self::Close => include_bytes!("../../../assets/icons/x.svg"),
            Self::Restore => include_bytes!("../../../assets/icons/arrow-u-up-left.svg"),
        }
    }

    fn history_allows(self, history: HistoryAvailability) -> bool {
        match self {
            Self::Back => history.allows(&Control::Back),
            Self::Forward => history.allows(&Control::Forward),
            _ => true,
        }
    }

    fn disabled_hint(self, context: ShortcutContext) -> Option<&'static str> {
        if !context.ae01_controls {
            return Some("Недоступно в локальном разделении");
        }
        self.unavailable(
            context.navigation_state(),
            self.history_allows(context.history),
        )
    }

    fn unavailable_history_hint(self, history: HistoryAvailability) -> Option<&'static str> {
        self.unavailable(NavigationState::Ready, self.history_allows(history))
    }

    fn history_badge(self, context: ShortcutContext) -> bool {
        context.navigation_state() == NavigationState::Ready
            && self.unavailable_history_hint(context.history).is_some()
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

    pub(super) fn button(
        self,
        context: ShortcutContext,
        metrics: ToolbarMetrics,
        colors: Palette,
        cx: &mut Context<StartPage>,
    ) -> gpui::Stateful<gpui::Div> {
        self.button_with_restore(context, metrics, colors, None, cx)
    }

    pub(super) fn button_with_restore(
        self,
        context: ShortcutContext,
        metrics: ToolbarMetrics,
        colors: Palette,
        restore: Option<RestoreContext>,
        cx: &mut Context<StartPage>,
    ) -> gpui::Stateful<gpui::Div> {
        let missing_restore = matches!(self, Self::Restore) && restore.is_none();
        if let Some(hint) = if missing_restore {
            Some("Восстановление недоступно: нет связи с сохранённой вкладкой")
        } else {
            self.disabled_hint(context)
        } {
            // Keep the toolbar layout stable without exposing a focusable action.
            return self
                .icon(colors.secondary, metrics)
                .when(self.history_badge(context), |icon| {
                    // Inset from the 2px control border, extending 3px
                    // past the arrow box without moving the arrow.
                    let inset = px((metrics.button - metrics.icon) / 2. - 5.);
                    icon.relative().child(
                        div()
                            .absolute()
                            .right(inset)
                            .bottom(inset)
                            .size(px(8.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(rgb(colors.secondary))
                            .bg(rgb(colors.window))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w(px(4.))
                                    .h(px(1.))
                                    .rounded(px(1.))
                                    .bg(rgb(colors.secondary)),
                            ),
                    )
                })
                .role(Role::Image)
                .aria_label(hint)
                .cursor_not_allowed()
                .tooltip(move |_, cx| cx.new(|_| Hint(hint, colors)).into());
        }
        self.icon(colors.text, metrics)
            .role(Role::Button)
            .aria_label(self.label())
            .when_some(self.shortcuts(context), |button, keys| {
                button.aria_keyshortcuts(keys)
            })
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .hover(|style| style.bg(rgb(colors.hover)))
            .active(|style| style.bg(rgb(colors.active)))
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .tooltip(move |_, cx| cx.new(|_| Hint(self.label(), colors)).into())
            .on_click(cx.listener(move |page, event, window, cx| {
                let current = ShortcutContext::for_page(page, window);
                // Old toolbar elements must not dispatch into a new binding, even if it is ready.
                if !self.permits_click(
                    current.navigation_state(),
                    self.history_allows(current.history),
                    context.binding,
                    current.binding,
                ) {
                    return;
                }
                match self {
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
                        if !restore.as_ref().is_some_and(|offer| {
                            offer.occurrence.permits(
                                page.restore_offer.as_ref(),
                                page.can_offer_restore() && !page.command_palette.is_open(),
                                offer.route.current(&page.registry, page.tab),
                            )
                        }) {
                            return;
                        }
                        page.restore_tab(cx);
                        if !page.closed && page.frame.is_some() {
                            if let Some(probe) = cx.try_global::<RestoreIconProbe>() {
                                (probe.0)(event, window, cx);
                            }
                            window.focus(&page.focus, cx);
                        }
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
        .when(
            cfg!(any(target_os = "windows", target_os = "linux")),
            |button| button.aria_keyshortcuts("Control+0"),
        )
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

pub(super) fn initialize_motion(cx: &mut App) {
    motion::initialize(cx);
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
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    use super::super::{Registry, StreamRoute, TabId};
    use super::*;
    use std::sync::Arc;

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn active_binding() -> Binding {
        let tab = TabId::new(1).unwrap();
        let (browser, owner) = StartPage::initial_browser(tab);
        StreamRoute::attach(&mut Registry::default(), &browser, owner, tab).binding
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn shortcut_metadata_tracks_focus_and_view_availability() {
        let open = ShortcutContext {
            closed: false,
            binding: Some(active_binding()),
            has_frame: true,
            web_focused: true,
            ae01_controls: true,
            history: HistoryAvailability::Unknown,
        };
        let address = ShortcutContext {
            web_focused: false,
            ..open
        };
        let closed = ShortcutContext {
            closed: true,
            ..open
        };
        let loading = ShortcutContext {
            has_frame: false,
            ..open
        };
        let offline = ShortcutContext {
            binding: None,
            ..open
        };

        assert_eq!(Action::Back.shortcuts(open), Some("Alt+ArrowLeft"));
        assert_eq!(Action::Forward.shortcuts(open), Some("Alt+ArrowRight"));
        assert_eq!(Action::Back.shortcuts(address), None);
        assert_eq!(Action::Forward.shortcuts(address), None);
        assert_eq!(Action::Reload.shortcuts(address), Some("Control+R F5"));
        assert_eq!(Action::Close.shortcuts(open), Some("Control+W"));
        assert_eq!(Action::Close.shortcuts(closed), None);
        assert_eq!(Action::Restore.shortcuts(open), None);
        assert_eq!(Action::Restore.shortcuts(closed), Some("Control+Shift+T"));
        assert_eq!(
            Action::Restore.shortcuts(ShortcutContext {
                binding: None,
                ..closed
            }),
            None
        );
        let preview = ShortcutContext {
            ae01_controls: false,
            ..open
        };
        for action in [
            Action::Back,
            Action::Forward,
            Action::Reload,
            Action::Close,
            Action::Restore,
        ] {
            assert!(action.shortcuts(preview).is_none());
            assert!(action.disabled_hint(preview).is_some());
        }
        for state in [closed, loading, offline] {
            for action in [Action::Back, Action::Forward, Action::Reload] {
                assert_eq!(action.shortcuts(state), None);
            }
        }
    }

    #[test]
    fn only_navigation_loses_its_actions_when_the_tab_closes() {
        for action in [Action::Back, Action::Forward, Action::Reload] {
            assert_eq!(action.unavailable(NavigationState::Ready, true), None);
            let reason = action
                .unavailable(NavigationState::Closed, false)
                .expect("explain the inactive icon");
            assert!(reason.contains(action.label()));
            assert!(reason.contains("вкладка закрыта"));
        }
        assert_eq!(
            Action::Close.unavailable(NavigationState::Ready, true),
            None
        );
        assert_eq!(
            Action::Restore.unavailable(NavigationState::Closed, false),
            None
        );
    }

    #[test]
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn known_unavailable_history_is_named_and_does_not_advertise_a_shortcut() {
        let context = ShortcutContext {
            closed: false,
            binding: Some(active_binding()),
            has_frame: true,
            web_focused: true,
            ae01_controls: true,
            history: HistoryAvailability::Snapshot {
                back: false,
                forward: true,
            },
        };
        assert_eq!(Action::Back.shortcuts(context), None);
        assert!(
            Action::Back
                .unavailable_history_hint(context.history)
                .unwrap()
                .contains("предыдущей страницы")
        );
        assert_eq!(Action::Forward.shortcuts(context), Some("Alt+ArrowRight"));
        assert_eq!(
            Action::Forward.unavailable_history_hint(context.history),
            None
        );
        assert_eq!(
            Action::Reload.unavailable_history_hint(context.history),
            None
        );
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
}
