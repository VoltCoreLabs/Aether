//! Shared vertical tab chrome; no host, navigation, or persistence.
use browser_domain::{BrowserState, TabId, WindowId};

pub const DEFAULT_WIDTH: u16 = 256;
pub const MIN_WIDTH: u16 = 180;
pub const MAX_WIDTH: u16 = 420;
pub const MIN_PAGE_WIDTH: u16 = 320;
pub const STANDARD_ROW_HEIGHT: u16 = 38;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreviewSide {
    Left,
    Right,
}

#[derive(Debug)]
pub struct ConflictingPreviewSides;

impl PreviewSide {
    pub fn from_args(
        args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    ) -> Result<Option<Self>, ConflictingPreviewSides> {
        let mut preview = None;
        for arg in args {
            let arg = arg.as_ref();
            let side = if arg == "--left-sidebar-preview" {
                Self::Left
            } else if arg == "--right-sidebar-preview" {
                Self::Right
            } else {
                continue;
            };
            if preview.is_some_and(|previous| previous != side) {
                return Err(ConflictingPreviewSides);
            }
            preview = Some(side);
        }
        Ok(preview)
    }
}

/// The stock preview has exactly one AE01 tab, not a local fixture pair.
pub fn single_preview_tab(
    browser: &BrowserState,
    window_id: WindowId,
    tab_id: TabId,
) -> Option<TabId> {
    let window = browser.window(window_id)?;
    let tab = browser.tab(tab_id)?;
    (window.tabs() == [tab_id]
        && window.active_tab() == Some(tab_id)
        && tab.window_id() == window_id)
        .then_some(tab_id)
}

/// Below the existing expanded minimum, leave the whole width to the page
/// instead of overlaying it or opening a new compact mode.
pub fn preview_width(window_width: f32, page_inset: f32) -> Option<u16> {
    if !window_width.is_finite() || !page_inset.is_finite() || page_inset < 0. {
        return None;
    }
    let available = (window_width - f32::from(MIN_PAGE_WIDTH) - 2. * page_inset).floor() as u16;
    (available >= MIN_WIDTH).then_some(available.min(DEFAULT_WIDTH))
}

/// Titles come from the owned host's title event, never from an address draft.
pub fn confirmed_tab_title(title: &str) -> String {
    let label: String = title
        .chars()
        .take(160)
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let label = label.trim();
    if label.is_empty() {
        "Вкладка".into()
    } else {
        label.into()
    }
}

#[cfg(feature = "native-ui")]
pub use native::{TabRowStyle, column, tab_row};

#[cfg(feature = "native-ui")]
mod native {
    use crate::theme::Palette;
    use gpui::{
        Context, Div, ElementId, Render, Role, SharedString, Stateful, Window, div, prelude::*, px,
        rgb, svg,
    };

    pub struct TabRowStyle {
        pub selected: bool,
        pub interactive: bool,
        pub show_title: bool,
        pub height: u16,
        pub icon: Option<&'static [u8]>,
    }

    struct TitleHint(SharedString, Palette);

    impl Render for TitleHint {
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
                .child(self.0.clone())
        }
    }

    pub fn column(width: u16, colors: Palette) -> Div {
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
    }

    /// The original vertical-tab geometry, tint and non-color selected marker,
    /// shared by the diagnostic and the stock window. Callers own actions.
    pub fn tab_row(
        id: impl Into<ElementId>,
        title: SharedString,
        style: TabRowStyle,
        colors: Palette,
    ) -> Stateful<Div> {
        let hint = title.clone();
        div()
            .id(id)
            .role(Role::Tab)
            .aria_label(title.clone())
            .aria_selected(style.selected)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(px(f32::from(style.height)))
            .w_full()
            .px(px(10.))
            .gap(px(8.))
            .rounded(px(12.))
            .border_2()
            .border_color(gpui::transparent_black())
            .text_size(px(13.))
            .line_height(px(18.))
            .when(style.selected, |row| {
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
            .when(style.interactive, |row| {
                row.cursor_pointer()
                    .hover(|style| style.bg(rgb(colors.hover)))
                    .active(|style| style.bg(rgb(colors.border)))
                    .focus_visible(|style| style.border_color(rgb(colors.accent)))
            })
            .tooltip(move |_, cx| cx.new(|_| TitleHint(hint.clone(), colors)).into())
            .when_some(style.icon, |row, icon| {
                row.child(
                    svg()
                        .data(icon)
                        .flex_none()
                        .size(px(16.))
                        .text_color(rgb(colors.text)),
                )
            })
            .when(style.show_title, |row| {
                row.child(div().flex_1().min_w_0().truncate().child(title))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use browser_domain::{BrowserCommand, ProfileId, WorkspaceId};

    fn single_window() -> (BrowserState, WindowId, TabId) {
        let mut browser = BrowserState::default();
        let profile_id = ProfileId::new(1).unwrap();
        let workspace_id = WorkspaceId::new(1).unwrap();
        let window_id = WindowId::new(1).unwrap();
        let tab_id = TabId::new(1).unwrap();
        for command in [
            BrowserCommand::CreateProfile {
                id: profile_id,
                name: "Test".into(),
            },
            BrowserCommand::CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Test".into(),
            },
            BrowserCommand::OpenWindow {
                id: window_id,
                profile_id,
                workspace_id,
            },
            BrowserCommand::OpenTab {
                id: tab_id,
                window_id,
            },
        ] {
            browser.dispatch(command).unwrap();
        }
        (browser, window_id, tab_id)
    }

    #[test]
    fn only_the_current_owned_tab_can_appear_selected() {
        let (mut browser, window_id, tab_id) = single_window();
        let other_id = TabId::new(2).unwrap();
        assert_eq!(
            single_preview_tab(&browser, window_id, tab_id),
            Some(tab_id)
        );
        assert_eq!(single_preview_tab(&browser, window_id, other_id), None);
        browser
            .dispatch(BrowserCommand::OpenTab {
                id: other_id,
                window_id,
            })
            .unwrap();
        assert_eq!(single_preview_tab(&browser, window_id, tab_id), None);
        assert_eq!(single_preview_tab(&browser, window_id, other_id), None);
    }

    #[test]
    fn closed_tab_has_no_row_and_only_domain_restore_brings_it_back() {
        let (mut browser, window_id, tab_id) = single_window();
        browser
            .dispatch(BrowserCommand::CloseTab { window_id, tab_id })
            .unwrap();
        assert_eq!(single_preview_tab(&browser, window_id, tab_id), None);
        browser
            .dispatch(BrowserCommand::RestoreClosedTab { window_id, tab_id })
            .unwrap();
        assert_eq!(
            single_preview_tab(&browser, window_id, tab_id),
            Some(tab_id)
        );
    }

    #[test]
    fn sidebar_preview_requires_an_unambiguous_opt_in() {
        use PreviewSide::{Left, Right};
        let left = "--left-sidebar-preview";
        let right = "--right-sidebar-preview";
        assert_eq!(PreviewSide::from_args(["--unrelated"]).unwrap(), None);
        assert_eq!(
            PreviewSide::from_args(std::iter::empty::<&str>()).unwrap(),
            None
        );
        assert_eq!(PreviewSide::from_args([left]).unwrap(), Some(Left));
        assert_eq!(PreviewSide::from_args([right, right]).unwrap(), Some(Right));
        for conflicting in [[left, right], [right, left]] {
            assert!(PreviewSide::from_args(conflicting).is_err());
        }
    }

    #[test]
    fn narrow_chrome_never_uses_the_webviews_width() {
        assert_eq!(preview_width(960., 8.), Some(256));
        assert_eq!(preview_width(592., 8.), Some(256));
        assert_eq!(preview_width(591.75, 8.), Some(255));
        assert_eq!(preview_width(516., 8.), Some(180));
        assert_eq!(preview_width(515.75, 8.), None);
        assert_eq!(preview_width(516., 16.), None);
        assert_eq!(preview_width(532., 16.), Some(180));
        assert_eq!(preview_width(f32::NAN, 8.), None);
    }

    #[test]
    fn label_is_confirmed_title_or_generic_tab_not_an_address() {
        assert_eq!(confirmed_tab_title(""), "Вкладка");
        assert_eq!(
            confirmed_tab_title("\nО проекте\u{2028}Aether\x08"),
            "О проекте Aether"
        );
        assert_eq!(confirmed_tab_title(&"я".repeat(200)).chars().count(), 160);
    }
}
