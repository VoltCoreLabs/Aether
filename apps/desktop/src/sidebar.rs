//! Shared vertical tab chrome; no host, navigation, or persistence.
use browser_domain::{BrowserState, TabId, WindowId};

pub const DEFAULT_WIDTH: u16 = 256;
pub const MIN_WIDTH: u16 = 180;
pub const RAIL_WIDTH: u16 = 56;
pub const MAX_WIDTH: u16 = 420;
pub const MIN_PAGE_WIDTH: u16 = 320;
pub const WIDTH_STEP: u16 = 8;
pub const STANDARD_ROW_HEIGHT: u16 = 38;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreviewSide {
    Left,
    Right,
}

#[derive(Debug)]
pub struct ConflictingPreviewSides;

impl PreviewSide {
    /// Plain desktop startup uses the left sidebar. Explicit diagnostic
    /// arguments keep their old behavior, including side conflicts.
    pub fn from_args(
        args: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
    ) -> Result<Option<Self>, ConflictingPreviewSides> {
        let mut args = args.into_iter().peekable();
        if args.peek().is_none() {
            return Ok(Some(Self::Left));
        }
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResizeArrow {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SidebarWidthLayout {
    pub current: u16,
    pub maximum: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SidebarPresentation {
    Expanded(SidebarWidthLayout),
    Rail { can_expand: bool },
}

impl SidebarPresentation {
    pub fn width(self) -> u16 {
        match self {
            Self::Expanded(layout) => layout.current,
            Self::Rail { .. } => RAIL_WIDTH,
        }
    }

    pub fn can_toggle(self) -> bool {
        !matches!(self, Self::Rail { can_expand: false })
    }

    pub fn is_rail(self) -> bool {
        matches!(self, Self::Rail { .. })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RailKey {
    Pass,
    Consume,
    Toggle,
}

/// Per-window stock sidebar sizes. Hiding and collapsing never change the
/// last chosen expanded width.
#[derive(Clone, Copy)]
pub struct SidebarWidth {
    expanded: u16,
    collapsed: bool,
    owns_b: bool,
}

impl Default for SidebarWidth {
    fn default() -> Self {
        Self {
            expanded: DEFAULT_WIDTH,
            collapsed: false,
            owns_b: false,
        }
    }
}

fn available_width(window_width: f32, page_inset: f32) -> Option<u16> {
    if !window_width.is_finite() || !page_inset.is_finite() || page_inset < 0. {
        return None;
    }
    Some((window_width - f32::from(MIN_PAGE_WIDTH) - 2. * page_inset).floor() as u16)
}

impl SidebarWidth {
    pub fn presentation(self, window_width: f32, page_inset: f32) -> Option<SidebarPresentation> {
        let available = available_width(window_width, page_inset)?;
        if self.collapsed {
            (available >= RAIL_WIDTH).then_some(SidebarPresentation::Rail {
                can_expand: available >= MIN_WIDTH,
            })
        } else {
            self.layout(window_width, page_inset)
                .map(SidebarPresentation::Expanded)
        }
    }

    pub fn layout(self, window_width: f32, page_inset: f32) -> Option<SidebarWidthLayout> {
        if self.collapsed {
            return None;
        }
        let maximum = available_width(window_width, page_inset)?.min(MAX_WIDTH);
        (maximum >= MIN_WIDTH).then_some(SidebarWidthLayout {
            current: self.expanded.min(maximum),
            maximum,
        })
    }

    pub fn toggle(&mut self, window_width: f32, page_inset: f32) -> bool {
        if !self
            .presentation(window_width, page_inset)
            .is_some_and(SidebarPresentation::can_toggle)
        {
            return false;
        }
        self.collapsed = !self.collapsed;
        true
    }

    /// Retire a lost release only on the next fresh B press. A held B and
    /// its release belong to the accepted chord even if Control is released.
    pub fn rail_key_down(
        &mut self,
        is_b: bool,
        exact_ctrl: bool,
        held: bool,
        available: bool,
    ) -> RailKey {
        if !is_b {
            return RailKey::Pass;
        }
        if held {
            return if self.owns_b {
                RailKey::Consume
            } else {
                RailKey::Pass
            };
        }
        self.owns_b = exact_ctrl && available;
        if self.owns_b {
            RailKey::Toggle
        } else {
            RailKey::Pass
        }
    }

    pub fn rail_key_up(&mut self, is_b: bool) -> bool {
        is_b && std::mem::take(&mut self.owns_b)
    }

    /// `None` means there is no grip. At a boundary the key can still be
    /// consumed without overwriting a width saved for a wider window.
    pub fn step(
        &mut self,
        side: PreviewSide,
        arrow: ResizeArrow,
        width: f32,
        inset: f32,
    ) -> Option<bool> {
        let SidebarWidthLayout { current, maximum } = self.layout(width, inset)?;
        let grows = matches!(
            (side, arrow),
            (PreviewSide::Left, ResizeArrow::Right) | (PreviewSide::Right, ResizeArrow::Left)
        );
        let next = if grows {
            current + WIDTH_STEP
        } else {
            current - WIDTH_STEP
        }
        .clamp(MIN_WIDTH, maximum);
        if next == current {
            return Some(false);
        }
        self.expanded = next;
        Some(true)
    }
}

/// A left-button gesture owned by the stock grip, not by WebContent.
#[derive(Default)]
pub struct SidebarGrab(GrabState);

#[derive(Default)]
enum GrabState {
    #[default]
    Idle,
    Resizing {
        side: PreviewSide,
        x: f32,
        start: u16,
        width: f32,
        inset: f32,
    },
    // Resize became invalid; keep the press out of WebContent until button-up.
    Cancelled,
    // A move reported no buttons. Let hover/scroll resume, but still absorb
    // a late release until a genuinely new left press supersedes this one.
    ReleasedOutside,
}

impl SidebarGrab {
    pub fn begin(
        &mut self,
        size: SidebarWidth,
        side: PreviewSide,
        x: f32,
        width: f32,
        inset: f32,
    ) -> bool {
        let Some(layout) = size.layout(width, inset).filter(|_| x.is_finite()) else {
            return false;
        };
        self.0 = GrabState::Resizing {
            side,
            x,
            start: layout.current,
            width,
            inset,
        };
        true
    }

    pub fn move_to(
        &mut self,
        size: &mut SidebarWidth,
        side: PreviewSide,
        x: f32,
        width: f32,
        inset: f32,
    ) -> bool {
        let GrabState::Resizing {
            side: captured_side,
            x: captured_x,
            start,
            width: captured_width,
            inset: captured_inset,
        } = self.0
        else {
            return false;
        };
        if side != captured_side
            || width != captured_width
            || inset != captured_inset
            || !x.is_finite()
        {
            return self.cancel_motion();
        }
        let Some(layout) = size.layout(width, inset) else {
            return self.cancel_motion();
        };
        let dx = f64::from(x) - f64::from(captured_x);
        let delta = match side {
            PreviewSide::Left => dx,
            PreviewSide::Right => -dx,
        };
        let next = (f64::from(start) + delta)
            .round()
            .clamp(f64::from(MIN_WIDTH), f64::from(layout.maximum)) as u16;
        if next == layout.current {
            return false;
        }
        size.expanded = next;
        true
    }

    pub fn is_resizing(&self) -> bool {
        matches!(self.0, GrabState::Resizing { .. })
    }

    pub fn blocks_pointer(&self) -> bool {
        self.is_resizing() || matches!(self.0, GrabState::Cancelled)
    }

    pub fn cancel_motion(&mut self) -> bool {
        if self.is_resizing() {
            self.0 = GrabState::Cancelled;
            true
        } else {
            false
        }
    }

    pub fn observe_no_buttons(&mut self) -> bool {
        if self.blocks_pointer() {
            self.0 = GrabState::ReleasedOutside;
            true
        } else {
            false
        }
    }

    pub fn finish(&mut self) -> bool {
        !matches!(std::mem::take(&mut self.0), GrabState::Idle)
    }
}

/// Below the existing expanded minimum, leave the whole width to the page
/// instead of overlaying it or opening a new compact mode.
pub fn preview_width(window_width: f32, page_inset: f32) -> Option<u16> {
    SidebarWidth::default()
        .layout(window_width, page_inset)
        .map(|layout| layout.current)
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

/// A temporary presentation of the current stock view, not a document commit or crash report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabActivity {
    Waiting,
    Loading,
    Unavailable,
}

impl TabActivity {
    /// A frame retained past a disconnected sender or binding is not live.
    pub fn for_open_view(connected: bool, bound: bool, frame: bool, loading: bool) -> Option<Self> {
        if !connected || !bound {
            Some(Self::Unavailable)
        } else if !frame {
            Some(Self::Waiting)
        } else {
            loading.then_some(Self::Loading)
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Waiting => "Ожидание первого кадра",
            Self::Loading => "Страница загружается",
            Self::Unavailable => "Нет связи с движком",
        }
    }

    #[cfg(feature = "native-ui")]
    fn caption(self) -> &'static str {
        match self {
            Self::Waiting => "Ожидание",
            Self::Loading => "Загрузка",
            Self::Unavailable => "Нет связи",
        }
    }

    pub fn accessible_title(title: &str, activity: Option<Self>) -> String {
        match activity {
            Some(activity) => format!("{title}: {}", activity.detail()),
            None => title.to_owned(),
        }
    }
}

#[cfg(feature = "native-ui")]
pub use native::{TabRowStyle, close_button, column, rail_tab_mark, rail_toggle, tab_row};

#[cfg(feature = "native-ui")]
mod native {
    use super::{SidebarPresentation, TabActivity};
    use crate::theme::Palette;
    use gpui::{
        Context, Div, ElementId, Render, Role, SharedString, Stateful, Window, div, prelude::*, px,
        rgb, svg,
    };
    use unicode_segmentation::UnicodeSegmentation;

    pub struct TabRowStyle {
        pub selected: bool,
        pub interactive: bool,
        pub show_title: bool,
        pub height: u16,
        pub icon: Option<&'static [u8]>,
        pub activity: Option<TabActivity>,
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

    pub fn rail_tab_mark(title: &str) -> String {
        // This is the confirmed title's initial, not a fabricated site icon.
        title.graphemes(true).next().unwrap_or_default().to_owned()
    }

    pub fn rail_toggle(presentation: SidebarPresentation, colors: Palette) -> Stateful<Div> {
        let rail = presentation.is_rail();
        let enabled = presentation.can_toggle();
        let hint = match (rail, enabled, cfg!(any(windows, target_os = "linux"))) {
            (_, false, _) => "Недостаточно места для раскрытия панели",
            (true, true, true) => "Развернуть панель (Ctrl+B)",
            (false, true, true) => "Свернуть панель (Ctrl+B)",
            (true, true, false) => "Развернуть панель",
            (false, true, false) => "Свернуть панель",
        };
        div()
            .id("stock-sidebar-rail-toggle")
            .aria_label(hint)
            .flex()
            .flex_none()
            .size(px(32.))
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .border_2()
            .border_color(gpui::transparent_black())
            .when(!enabled, |button| {
                button.role(Role::Image).cursor_not_allowed()
            })
            .when(enabled, |button| {
                button
                    .role(Role::Button)
                    .aria_expanded(!rail)
                    .when(cfg!(any(windows, target_os = "linux")), |button| {
                        button.aria_keyshortcuts("Control+B")
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(colors.hover)))
                    .active(|style| style.bg(rgb(colors.active)))
                    .focus_visible(|style| style.border_color(rgb(colors.accent)))
            })
            .tooltip(move |_, cx| cx.new(|_| TitleHint(hint.into(), colors)).into())
            .child(
                svg()
                    .data(include_bytes!("../../../assets/icons/sidebar-simple.svg").as_slice())
                    .size(px(18.))
                    .text_color(rgb(if enabled {
                        colors.text
                    } else {
                        colors.secondary
                    })),
            )
    }

    /// One independently focusable action for this specific opening.
    pub fn close_button(focus: &gpui::FocusHandle, title: &str, colors: Palette) -> Stateful<Div> {
        let label = SharedString::from(format!("Закрыть вкладку «{title}»"));
        div()
            .id(focus)
            .role(Role::Button)
            .aria_label(label.clone())
            .when(cfg!(any(windows, target_os = "linux")), |button| {
                button.aria_keyshortcuts("Control+W")
            })
            .track_focus(focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(30.))
            .mr(px(2.))
            .rounded(px(10.))
            .border_2()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .hover(|style| style.bg(rgb(colors.hover)))
            .active(|style| style.bg(rgb(colors.border)))
            .focus_visible(|style| style.border_color(rgb(colors.accent)))
            .tooltip(move |_, cx| cx.new(|_| TitleHint(label.clone(), colors)).into())
            .child(
                svg()
                    .data(include_bytes!("../../../assets/icons/x.svg").as_slice())
                    .size(px(16.))
                    .text_color(rgb(colors.text)),
            )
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
        let hint = style.activity.map_or_else(
            || title.clone(),
            |state| SharedString::from(TabActivity::accessible_title(&title, Some(state))),
        );
        div()
            .id(id)
            .role(Role::Tab)
            .aria_label(hint.clone())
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
            .when_some(style.activity, |row, activity| {
                let badge = div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .text_color(rgb(colors.text))
                    .bg(rgb(colors.secondary_surface))
                    .rounded(px(7.));
                if style.show_title {
                    row.child(badge.px(px(5.)).child(activity.caption()))
                } else {
                    // The compact rail displays a state, never a fake favicon or progress count.
                    let badge = badge.size(px(18.));
                    let badge = match activity {
                        TabActivity::Waiting => badge.child("…"),
                        TabActivity::Loading => {
                            badge.child(svg().size(px(14.)).text_color(rgb(colors.text)).data(
                                include_bytes!("../../../assets/icons/spinner-gap.svg").as_slice(),
                            ))
                        }
                        TabActivity::Unavailable => badge.child("!"),
                    };
                    row.justify_center().child(badge)
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_status_requires_its_real_surface_not_merely_a_load_signal() {
        use TabActivity::{Loading, Unavailable, Waiting};
        for loading in [false, true] {
            for (sender, binding) in [(false, false), (false, true), (true, false)] {
                assert_eq!(
                    TabActivity::for_open_view(sender, binding, true, loading),
                    Some(Unavailable)
                );
            }
            assert_eq!(
                TabActivity::for_open_view(true, true, false, loading),
                Some(Waiting)
            );
        }
        assert_eq!(TabActivity::for_open_view(true, true, true, false), None);
        assert_eq!(
            TabActivity::for_open_view(true, true, true, true),
            Some(Loading)
        );
    }

    #[test]
    fn tab_activity_is_part_of_the_name_even_when_the_rail_hides_the_title() {
        let title = confirmed_tab_title("Aether");
        assert_eq!(TabActivity::accessible_title(&title, None), "Aether");
        for (state, expected) in [
            (TabActivity::Waiting, "Aether: Ожидание первого кадра"),
            (TabActivity::Loading, "Aether: Страница загружается"),
            (TabActivity::Unavailable, "Aether: Нет связи с движком"),
        ] {
            assert_eq!(TabActivity::accessible_title(&title, Some(state)), expected);
        }
    }

    #[test]
    fn stock_rail_keeps_a_real_column_and_restores_the_expanded_width() {
        let mut width = SidebarWidth::default();
        assert_eq!(width.presentation(960., 8.).unwrap().width(), DEFAULT_WIDTH);
        assert_eq!(
            width.step(PreviewSide::Left, ResizeArrow::Right, 960., 8.),
            Some(true)
        );
        assert!(width.toggle(960., 8.));
        assert_eq!(
            width.presentation(960., 8.),
            Some(SidebarPresentation::Rail { can_expand: true })
        );
        assert_eq!(width.presentation(392., 8.).unwrap().width(), RAIL_WIDTH);
        assert_eq!(width.presentation(391., 8.), None);
        assert_eq!(width.presentation(f32::NAN, 8.), None);
        assert_eq!(
            width.presentation(515., 8.),
            Some(SidebarPresentation::Rail { can_expand: false })
        );
        assert!(!width.toggle(515., 8.));
        assert_eq!(
            width.step(PreviewSide::Right, ResizeArrow::Left, 960., 8.),
            None
        );
        assert!(width.toggle(516., 8.));
        assert_eq!(width.presentation(516., 8.).unwrap().width(), MIN_WIDTH);
        assert_eq!(width.presentation(515., 8.), None);
        assert_eq!(
            width.presentation(960., 8.).unwrap().width(),
            DEFAULT_WIDTH + WIDTH_STEP
        );
    }

    #[test]
    fn ctrl_b_owns_only_its_accepted_press_repeat_and_release() {
        let mut width = SidebarWidth::default();
        for (b, ctrl, available) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            assert_eq!(
                width.rail_key_down(b, ctrl, false, available),
                RailKey::Pass
            );
            assert!(!width.rail_key_up(b));
        }
        assert_eq!(width.rail_key_down(true, true, true, true), RailKey::Pass);
        assert_eq!(
            width.rail_key_down(true, true, false, true),
            RailKey::Toggle
        );
        assert_eq!(
            width.rail_key_down(true, false, true, false),
            RailKey::Consume
        );
        assert!(!width.rail_key_up(false));
        assert!(width.rail_key_up(true));
        assert!(!width.rail_key_up(true));

        let mut grab = SidebarGrab::default();
        assert!(grab.begin(width, PreviewSide::Left, 250., 960., 8.));
        assert_eq!(
            width.rail_key_down(true, true, false, !grab.blocks_pointer()),
            RailKey::Pass
        );
        assert!(grab.is_resizing());
        assert!(!width.rail_key_up(true));
        assert!(grab.finish());
        assert_eq!(
            width.rail_key_down(true, true, false, true),
            RailKey::Toggle
        );
        // A fresh unmodified B must not inherit an older lost release.
        assert_eq!(width.rail_key_down(true, false, false, true), RailKey::Pass);
        assert!(!width.rail_key_up(true));
    }

    #[test]
    fn pointer_resize_tracks_the_grab_offset_and_mirrors_both_sides() {
        for (side, direction) in [(PreviewSide::Left, 1.), (PreviewSide::Right, -1.)] {
            let mut width = SidebarWidth::default();
            let mut grab = SidebarGrab::default();
            assert!(!grab.blocks_pointer());
            assert!(!grab.move_to(&mut width, side, 240., 900., 8.));
            assert!(grab.begin(width, side, 300., 900., 8.));
            assert!(!grab.move_to(&mut width, side, 300., 900., 8.));
            assert!(grab.move_to(&mut width, side, 300. + direction * 35., 900., 8.));
            assert_eq!(width.layout(900., 8.).unwrap().current, 291);
            assert!(grab.move_to(&mut width, side, 300. + direction * 1000., 900., 8.));
            assert_eq!(width.layout(900., 8.).unwrap().current, MAX_WIDTH);
            assert!(grab.move_to(&mut width, side, 300. - direction * 1000., 900., 8.));
            assert_eq!(width.layout(900., 8.).unwrap().current, MIN_WIDTH);
            assert!(grab.finish());
            assert!(!grab.finish());
            assert!(!grab.move_to(&mut width, side, 300., 900., 8.));
        }
    }

    #[test]
    fn drag_at_a_temporary_limit_keeps_the_wide_preference_and_page_budget() {
        let side = PreviewSide::Left;
        let mut width = SidebarWidth {
            expanded: MAX_WIDTH,
            ..SidebarWidth::default()
        };
        let mut grab = SidebarGrab::default();
        assert!(!grab.begin(width, side, 200., 500., 8.));
        assert!(!grab.begin(width, side, f32::NAN, 560., 8.));
        assert!(grab.begin(width, side, 200., 560., 8.));
        assert!(!grab.move_to(&mut width, side, 245., 560., 8.));
        let narrow = width.layout(560., 8.).unwrap().current;
        assert_eq!(560 - narrow - 16, MIN_PAGE_WIDTH);
        assert_eq!(width.layout(900., 8.).unwrap().current, MAX_WIDTH);
        assert!(grab.move_to(&mut width, side, 192., 560., 8.));
        assert_eq!(width.layout(900., 8.).unwrap().current, narrow - 8);
    }

    #[test]
    fn a_stale_drag_never_restarts_and_a_late_release_stays_owned() {
        let side = PreviewSide::Right;
        let mut width = SidebarWidth::default();
        let mut grab = SidebarGrab::default();
        assert!(grab.begin(width, side, 640., 900., 8.));
        assert!(grab.move_to(&mut width, side, 620., 850., 8.));
        assert!(!grab.is_resizing() && grab.blocks_pointer());
        assert!(!grab.move_to(&mut width, side, 620., 900., 8.));
        assert_eq!(width.layout(900., 8.).unwrap().current, DEFAULT_WIDTH);
        assert!(grab.observe_no_buttons());
        assert!(!grab.blocks_pointer());
        assert!(grab.finish());
        assert!(grab.begin(width, side, 640., 900., 8.));
        assert!(grab.move_to(&mut width, PreviewSide::Left, 620., 900., 8.));
        assert!(!grab.is_resizing());
        assert!(grab.finish());
        assert!(grab.begin(width, side, 640., 900., 8.));
        assert!(grab.move_to(&mut width, side, f32::NAN, 900., 8.));
        assert!(grab.blocks_pointer());
        assert_eq!(width.layout(900., 8.).unwrap().current, DEFAULT_WIDTH);
    }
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
    fn stock_desktop_without_arguments_selects_the_left_sidebar() {
        assert_eq!(
            PreviewSide::from_args(std::iter::empty::<&std::ffi::OsStr>()).unwrap(),
            Some(PreviewSide::Left)
        );
    }

    #[test]
    fn explicit_sidebar_arguments_keep_their_previous_scope_and_conflict_rules() {
        use PreviewSide::{Left, Right};
        let left = "--left-sidebar-preview";
        let right = "--right-sidebar-preview";
        assert_eq!(PreviewSide::from_args(["--unrelated"]).unwrap(), None);
        assert_eq!(
            PreviewSide::from_args(["--history-controls"]).unwrap(),
            None
        );
        assert_eq!(PreviewSide::from_args([left]).unwrap(), Some(Left));
        assert_eq!(PreviewSide::from_args([right]).unwrap(), Some(Right));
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
    fn keyboard_width_moves_the_inner_edge_on_both_sides() {
        use ResizeArrow::{Left as ArrowLeft, Right as ArrowRight};

        for (side, grow, shrink) in [
            (PreviewSide::Left, ArrowRight, ArrowLeft),
            (PreviewSide::Right, ArrowLeft, ArrowRight),
        ] {
            let mut width = SidebarWidth::default();
            let shown = |width: SidebarWidth| width.layout(960., 8.).unwrap().current;
            assert_eq!(shown(width), 256);
            assert_eq!(width.step(side, grow, 960., 8.), Some(true));
            assert_eq!(shown(width), 264);
            assert_eq!(width.step(side, shrink, 960., 8.), Some(true));
            assert_eq!(shown(width), 256);
            for _ in 0..40 {
                width.step(side, grow, 960., 8.);
            }
            assert_eq!(shown(width), 420);
            assert_eq!(width.step(side, grow, 960., 8.), Some(false));
            for _ in 0..40 {
                width.step(side, shrink, 960., 8.);
            }
            assert_eq!(shown(width), 180);
            assert_eq!(width.step(side, shrink, 960., 8.), Some(false));
        }
    }

    #[test]
    fn a_temporarily_narrow_window_does_not_erase_the_requested_width() {
        use ResizeArrow::{Left, Right};

        let mut width = SidebarWidth::default();
        for _ in 0..20 {
            width.step(PreviewSide::Left, Right, 960., 8.);
        }
        assert_eq!(width.layout(960., 8.).unwrap().current, 416);
        let narrow = width.layout(540., 8.).unwrap();
        assert_eq!((narrow.current, narrow.maximum), (204, 204));
        assert_eq!(540 - 16 - narrow.current, MIN_PAGE_WIDTH);
        assert_eq!(width.step(PreviewSide::Left, Right, 540., 8.), Some(false));
        for (viewport, inset) in [(515.75, 8.), (532., 17.), (f32::NAN, 8.), (560., -1.)] {
            assert_eq!(width.layout(viewport, inset), None);
            assert_eq!(width.step(PreviewSide::Left, Left, viewport, inset), None);
        }
        assert_eq!(width.layout(960., 8.).unwrap().current, 416);
        // An explicit key in the narrow, still visible pane starts from its
        // current width, not the stored width of the old wider window.
        assert_eq!(width.step(PreviewSide::Left, Left, 540., 8.), Some(true));
        assert_eq!(width.layout(960., 8.).unwrap().current, 196);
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
