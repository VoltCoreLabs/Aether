//! Check the real stock sidebar in the already-owned native preview.
#[path = "sidebar_rail_paint.rs"]
mod paint;

use super::{
    App, Control, PreviewSide, StartPage, StreamRoute, TabId, Window, WindowId, history_press, px,
    sidebar,
};
use gpui::{Entity, KeyDownEvent, KeyUpEvent, Keystroke, PlatformInput};

fn press(window: &mut Window, cx: &mut App, key: &'static str, held: bool) -> bool {
    window
        .dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse(key).unwrap(),
                is_held: held,
                prefer_character_input: false,
            }),
            cx,
        )
        .default_prevented
}

fn release(window: &mut Window, cx: &mut App, key: &'static str) -> bool {
    window
        .dispatch_event(
            PlatformInput::KeyUp(KeyUpEvent {
                keystroke: Keystroke::parse(key).unwrap(),
            }),
            cx,
        )
        .default_prevented
}

fn audit_key(
    entity: &Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    phase: &'static str,
    dispatch: impl FnOnce(&mut Window, &mut App) -> bool,
) {
    let (observe, commands) = std::sync::mpsc::sync_channel::<Control>(8);
    let live = entity
        .update(cx, |page, _| page.input.replace(observe))
        .expect("same live sender");
    let handled = dispatch(window, cx);
    assert!(
        entity
            .update(cx, |page, _| page.input.replace(live))
            .is_some(),
        "sidebar key audit lost the live sender"
    );
    assert!(handled, "sidebar chord {phase} was not consumed");
    assert!(
        commands.try_iter().next().is_none(),
        "sidebar chord {phase} sent a control to the page"
    );
}

pub(super) fn assert_width(
    entity: &Entity<StartPage>,
    window: &Window,
    cx: &App,
    side: PreviewSide,
    expected: u16,
) {
    let page = entity.read(cx);
    let (placed, panel) = page.sidebar_presentation(window).expect("owned sidebar");
    assert_eq!((placed, panel.width()), (side, expected));
    let width = f32::from(window.viewport_size().width);
    let panel_width = f32::from(expected);
    let inset = page.viewport.inset;
    let bounds = page.bounds.get();
    let page_x = match side {
        PreviewSide::Left => panel_width,
        PreviewSide::Right => 0.,
    };
    assert!((f32::from(bounds.origin.x) - page_x - inset).abs() <= 1.);
    assert!((f32::from(bounds.size.width) - (width - panel_width - 2. * inset)).abs() <= 1.);
    assert!(bounds.size.width >= px(f32::from(sidebar::MIN_PAGE_WIDTH)));
}

pub(super) fn check(
    entity: &Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    side: PreviewSide,
    route: StreamRoute,
) {
    let page = entity.read(cx);
    let (_, before) = page
        .sidebar_layout(window)
        .expect("restored expanded layout");
    let owner = window.window_handle().window_id();
    let tab = page.tab;
    let owning_window = page.window_id;
    let splitter = page.sidebar_resize_focus.clone();
    let toggle = page.sidebar_toggle_focus.clone();
    let web = page.focus.clone();

    assert!((0..16).any(|_| {
        history_press(window, cx, "tab", None);
        splitter.is_focused(window)
    }));
    assert!(!press(window, cx, "ctrl-alt-b", false));
    assert!(!release(window, cx, "b"));
    assert_width(entity, window, cx, side, before.current);
    assert!(press(window, cx, "ctrl-b", false));
    // The release might arrive after Control was released. It still belongs
    // to this chord, but a later unrelated release does not.
    assert!(press(window, cx, "ctrl-b", true));
    assert!(release(window, cx, "b"));
    assert!(!release(window, cx, "b"));
    window.draw(cx).clear(cx);
    assert_width(entity, window, cx, side, sidebar::RAIL_WIDTH);
    assert!(toggle.is_focused(window) && !splitter.is_focused(window));
    let page = entity.read(cx);
    assert!(
        !page.can_close_sidebar_tab(&page.sidebar_close_focus, route, window),
        "a stale click in the compact rail may not close the tab"
    );

    history_press(window, cx, "ctrl-l", None);
    assert!((0..16).any(|_| {
        history_press(window, cx, "tab", None);
        toggle.is_focused(window)
    }));
    history_press(window, cx, "enter", None);
    window.draw(cx).clear(cx);
    assert_width(entity, window, cx, side, before.current);
    assert!(splitter.is_focused(window));

    history_press(window, cx, "ctrl-l", None);
    history_press(window, cx, "escape", None);
    // Resolve the preceding focus/layout work with the real sender in place.
    window.draw(cx).clear(cx);
    assert!(web.is_focused(window));
    for expected in [sidebar::RAIL_WIDTH, before.current] {
        audit_key(entity, window, cx, "Down", |window, cx| {
            press(window, cx, "ctrl-b", false)
        });
        // GPUI draws a dirty window before dispatching the next key, including
        // KeyUp. Commit the real dock resize with the live sender restored
        // between the two isolated input audits, not through either audit.
        window.draw(cx).clear(cx);
        assert_width(entity, window, cx, side, expected);
        assert!(
            web.is_focused(window),
            "sidebar layout moved WebContent focus"
        );

        audit_key(entity, window, cx, "Up", |window, cx| {
            release(window, cx, "ctrl-b")
        });
        assert!(
            web.is_focused(window),
            "focus outside the sidebar must not move"
        );
        let page = entity.read(cx);
        assert!(
            window.window_handle().window_id() == owner
                && page.window_id == owning_window
                && page.tab == tab
                && route.current(&page.registry, tab)
                && sidebar::single_preview_tab(&page.browser, owning_window, tab) == Some(tab)
        );
    }
    super::sidebar_position::exercise(entity, window, cx, side);
    println!(
        "Aether: stock {side:?} sidebar 56px rail, Ctrl+B ownership and focus restoration passed"
    );
}

/// The hosted visual phase operates on the original drag window. Each check
/// validates actual GPUI layout/focus and the still-current ordinary live tab.
pub(super) struct VisualCheck {
    side: PreviewSide,
    owner: u64,
    browser_window: WindowId,
    tab: TabId,
    route: StreamRoute,
    before_width: u32,
    paint: paint::Witness,
}

impl VisualCheck {
    pub(super) fn collapse(
        entity: &Entity<StartPage>,
        window: &mut Window,
        cx: &mut App,
        side: PreviewSide,
        route: StreamRoute,
    ) -> Self {
        let page = entity.read(cx);
        let probe = Self {
            side,
            owner: window.window_handle().window_id().as_u64(),
            browser_window: page.window_id,
            tab: page.tab,
            route,
            before_width: (f32::from(page.bounds.get().size.width) * window.scale_factor()).round()
                as u32,
            paint: paint::Witness::default(),
        };
        probe.assert_owner(page, window);
        assert_width(entity, window, cx, side, sidebar::MAX_WIDTH);
        assert!(page.sidebar_resize_focus.is_focused(window));
        assert!(press(window, cx, "ctrl-b", false));
        assert!(release(window, cx, "b"));
        probe
    }

    /// A size match alone can carry old layout in a newly sized AE01 image.
    /// Observe the first match, then keep that exact immutable image and
    /// viewport throughout the existing ready/ACK exchange.
    pub(super) fn observe_paint(
        &mut self,
        page: &StartPage,
        scale: f32,
        viewport: Option<[u32; 4]>,
    ) -> bool {
        let frame = viewport.map(|viewport| {
            let image = page.frame.as_ref().expect("matched owned rail image");
            (
                paint::FrameKey {
                    image: image.id.0,
                    viewport,
                    scale_bits: scale.to_bits(),
                },
                image.as_bytes(0),
            )
        });
        let was_pinned = self.paint.is_pinned();
        match self.paint.observe(frame, self.before_width) {
            None => false,
            Some(paint::Layout::Current) => {
                if !was_pinned {
                    eprintln!("Aether owned rail paint: confirmed-current");
                }
                true
            }
            Some(paint::Layout::Stale) => {
                eprintln!("Aether owned rail paint: stale");
                panic!("first size-matched owned rail image retained the previous layout");
            }
            Some(paint::Layout::Inconclusive) => {
                eprintln!("Aether owned rail paint: inconclusive");
                panic!("owned rail paint was unrecognised or changed before ACK");
            }
        }
    }

    pub(super) fn collapsed(
        &self,
        entity: &Entity<StartPage>,
        window: &Window,
        cx: &App,
    ) -> (f32, u16) {
        let page = entity.read(cx);
        self.assert_owner(page, window);
        assert_width(entity, window, cx, self.side, sidebar::RAIL_WIDTH);
        assert!(page.sidebar_toggle_focus.is_focused(window));
        assert!(!page.sidebar_resize_focus.is_focused(window));
        let bounds = page.bounds.get();
        // Relative to the actual content row: 8 px padding followed by the
        // center of the real 32 px toggle, not a fake capture-only indicator.
        let toggle_y = f32::from(bounds.origin.y) - page.viewport.inset + 24.;
        (toggle_y, f32::from(bounds.size.width).floor() as u16)
    }

    pub(super) fn restored(&self, entity: &Entity<StartPage>, window: &Window, cx: &App) {
        let page = entity.read(cx);
        self.assert_owner(page, window);
        assert_width(entity, window, cx, self.side, sidebar::MAX_WIDTH);
        assert!(page.sidebar_resize_focus.is_focused(window));
        assert!(!page.sidebar_toggle_focus.is_focused(window));
    }

    fn assert_owner(&self, page: &StartPage, window: &Window) {
        assert!(
            window.window_handle().window_id().as_u64() == self.owner
                && page.window_id == self.browser_window
                && page.tab == self.tab
                && self.route.current(&page.registry, self.tab)
                && sidebar::single_preview_tab(&page.browser, self.browser_window, self.tab)
                    == Some(self.tab)
        );
    }
}
