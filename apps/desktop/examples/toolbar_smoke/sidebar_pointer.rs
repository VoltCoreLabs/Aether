//! Hosted proof in the stock owned window; not OS-level pointer capture.
use super::{
    App, Control, Pixels, Point, PreviewSide, StartPage, Window, history_press, px, sidebar,
};
use gpui::{
    Entity, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point,
};
use std::sync::mpsc::sync_channel;

pub(super) fn grip_x(side: PreviewSide, width: u16, window: &Window) -> f32 {
    let width = f32::from(width);
    match side {
        PreviewSide::Left => width - 4.,
        PreviewSide::Right => f32::from(window.viewport_size().width) - width + 4.,
    }
}

fn observe(
    entity: &Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    event: PlatformInput,
    relay: bool,
) -> Vec<u8> {
    // Substitute only for this synchronous dispatch; restore the live sender
    // before any frame/layout work. Relay the positive control's real messages.
    let (audit, observed) = sync_channel(16);
    let live = entity
        .update(cx, |page, _| page.input.replace(audit))
        .expect("live owned control sender");
    window.dispatch_event(event, cx);
    let audit = entity.update(cx, |page, _| page.input.replace(live.clone()));
    assert!(audit.is_some(), "the dispatch must retain the same session");
    drop(audit);
    let mut pointer = Vec::new();
    for command in observed.try_iter() {
        if let Control::Pointer(tag, ..) = command {
            pointer.push(tag);
        }
        if relay {
            assert!(
                live.try_send(command).is_ok(),
                "live positive-control queue"
            );
        }
    }
    pointer
}

fn down(position: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 1,
        ..Default::default()
    })
}

fn up(position: Point<Pixels>) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count: 1,
        ..Default::default()
    })
}

pub(super) fn begin(
    entity: &Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    side: PreviewSide,
) -> Point<Pixels> {
    assert!(
        window.is_window_active(),
        "owned sidebar window must be active for pointer proof"
    );
    let page = entity.read(cx);
    let (placed, panel) = page.sidebar_layout(window).expect("expanded stock sidebar");
    assert_eq!(placed, side);
    assert_eq!(panel.current, sidebar::DEFAULT_WIDTH + sidebar::WIDTH_STEP);
    assert_eq!(panel.maximum, sidebar::MAX_WIDTH);
    let bounds = page.bounds.get();
    let y = bounds.origin.y + px(32.);
    let grip = point(px(grip_x(side, panel.current, window)), y);
    let release = point(window.viewport_size().width / 2., y);
    let scale = window.scale_factor();
    assert!(
        page.viewport.pointer(bounds, grip, scale).is_none(),
        "down is not over WebContent"
    );
    assert!(
        page.viewport.pointer(bounds, release, scale).is_some(),
        "held move goes over WebContent"
    );
    let position_grip = PlatformInput::MouseMove(MouseMoveEvent {
        position: grip,
        ..Default::default()
    });
    assert!(observe(entity, window, cx, position_grip, false).is_empty());
    assert!(observe(entity, window, cx, down(grip), false).is_empty());
    assert!(
        entity.read(cx).sidebar_grab.is_resizing(),
        "real grip handler owns down"
    );
    let move_held = PlatformInput::MouseMove(MouseMoveEvent {
        position: release,
        pressed_button: Some(MouseButton::Left),
        ..Default::default()
    });
    assert!(
        observe(entity, window, cx, move_held, false).is_empty(),
        "drag move leaked to page"
    );
    assert_eq!(
        entity.read(cx).sidebar_layout(window).unwrap().1.current,
        sidebar::MAX_WIDTH
    );
    release
}

pub(super) fn finish(
    entity: &Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    release: Point<Pixels>,
) {
    let page = entity.read(cx);
    let (side, panel) = page
        .sidebar_layout(window)
        .expect("pointer-resized stock sidebar");
    assert_eq!(panel.current, sidebar::MAX_WIDTH);
    let bounds = page.bounds.get();
    let width = f32::from(window.viewport_size().width);
    let inset = page.viewport.inset;
    let sidebar_width = f32::from(panel.current);
    let page_x = if side == PreviewSide::Left {
        sidebar_width
    } else {
        0.
    };
    assert!((f32::from(bounds.origin.x) - page_x - inset).abs() <= 1.);
    assert!((f32::from(bounds.size.width) - (width - sidebar_width - 2. * inset)).abs() <= 1.);
    assert!(bounds.size.width >= px(f32::from(sidebar::MIN_PAGE_WIDTH)));
    assert!(
        page.viewport
            .pointer(bounds, release, window.scale_factor())
            .is_some(),
        "up really is over the resized page"
    );
    assert!(
        observe(entity, window, cx, up(release), false).is_empty(),
        "grip release leaked to WebContent"
    );
    assert!(!entity.read(cx).sidebar_grab.blocks_pointer());

    assert_eq!(observe(entity, window, cx, down(release), true), [b'D']);
    assert_eq!(observe(entity, window, cx, up(release), true), [b'U']);
    let page = entity.read(cx);
    assert!(
        page.focus.is_focused(window),
        "ordinary page click works immediately after dragging"
    );
    let splitter = page.sidebar_resize_focus.clone();
    // An actual Tab (not a mocked focus) exposes the existing focus marker in
    // the PNG. Width was already proved from pointer input before these Tabs.
    assert!(
        (0..16).any(|_| {
            history_press(window, cx, "tab", None);
            splitter.is_focused(window)
        }),
        "the dragged splitter must remain keyboard-reachable"
    );
}
