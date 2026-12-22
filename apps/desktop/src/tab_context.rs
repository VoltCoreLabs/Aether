//! A transient menu for one rendered stock tab opening, never the web page.
use super::{ContentSurface, Control, Palette, StartPage, StreamRoute};
use gpui::{
    Bounds, ClickEvent, Context, Div, FocusHandle, KeyDownEvent, Modifiers, MouseButton, Pixels,
    Point, Role, Stateful, Window, anchored, div, prelude::*, px, rgb, svg,
};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Item {
    Reload,
    Close,
}

impl Item {
    fn action(self) -> super::toolbar::Action {
        match self {
            Self::Reload => super::toolbar::Action::Reload,
            Self::Close => super::toolbar::Action::Close,
        }
    }

    fn available(self, page: &StartPage) -> bool {
        self == Self::Close || page.content_surface() == ContentSurface::Live
    }
}

struct Open {
    focus: FocusHandle,
    opening: FocusHandle,
    route: StreamRoute,
    anchor: Point<Pixels>,
    selected: Item,
}

#[derive(Default)]
pub(super) struct TabContext {
    pub(super) row: Rc<Cell<Option<Bounds<Pixels>>>>,
    open: Option<Open>,
}

impl TabContext {
    pub(super) fn focus(&self) -> Option<FocusHandle> {
        self.open.as_ref().map(|m| m.focus.clone())
    }
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }
}

fn owns(page: &StartPage, opening: &FocusHandle, route: StreamRoute, window: &Window) -> bool {
    &page.sidebar_close_focus == opening
        && page.sidebar_close_route() == Some(route)
        && page.sidebar_presentation(window).is_some()
        && !page.sidebar_grab.blocks_pointer()
        && page.split_preview.is_none()
}

fn open(
    page: &mut StartPage,
    opening: &FocusHandle,
    route: StreamRoute,
    anchor: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<StartPage>,
) {
    if !owns(page, opening, route, window) {
        return;
    }
    let focus = cx.focus_handle();
    let selected = if Item::Reload.available(page) {
        Item::Reload
    } else {
        Item::Close
    };
    page.tab_context.open = Some(Open {
        focus: focus.clone(),
        opening: opening.clone(),
        route,
        anchor,
        selected,
    });
    window.focus(&focus, cx);
    cx.notify();
}

pub(super) fn trigger(
    row: Stateful<Div>,
    page: &StartPage,
    route: StreamRoute,
    cx: &mut Context<StartPage>,
) -> Stateful<Div> {
    let pointer_opening = page.sidebar_close_focus.clone();
    let keyboard_opening = pointer_opening.clone();
    row.track_focus(&page.sidebar_tab_focus)
        .aria_keyshortcuts("Shift+F10")
        .aria_expanded(page.tab_context.is_open())
        .on_aux_click(cx.listener(move |page, e: &ClickEvent, window, cx| {
            if let ClickEvent::Mouse(click) = e
                && click.up.button == MouseButton::Right
            {
                window.prevent_default();
                cx.stop_propagation();
                open(page, &pointer_opening, route, e.position(), window, cx);
            }
        }))
        .on_key_down(cx.listener(move |page, e: &KeyDownEvent, window, cx| {
            if page.sidebar_tab_focus.is_focused(window)
                && e.keystroke.key == "f10"
                && e.keystroke.modifiers == Modifiers::shift()
            {
                window.prevent_default();
                cx.stop_propagation();
                if !e.is_held
                    && let Some(bounds) = page.tab_context.row.get()
                {
                    open(
                        page,
                        &keyboard_opening,
                        route,
                        bounds.bottom_left(),
                        window,
                        cx,
                    );
                }
            }
        }))
}

fn dismiss(page: &mut StartPage, window: &mut Window, cx: &mut Context<StartPage>) {
    let Some(open) = page.tab_context.open.take() else {
        return;
    };
    let focus = if owns(page, &open.opening, open.route, window) {
        &page.sidebar_tab_focus
    } else {
        &page.address_focus
    };
    window.focus(focus, cx);
    cx.notify();
}

/// A closed/reopened row may keep both TabId and the underlying AE01 view.
/// Retire its old menu without stealing focus from a different control.
pub(super) fn reconcile(page: &mut StartPage, window: &mut Window, cx: &mut Context<StartPage>) {
    let Some(open) = &page.tab_context.open else {
        return;
    };
    if !open.focus.is_focused(window) {
        page.tab_context.open = None;
    } else if !owns(page, &open.opening, open.route, window) {
        dismiss(page, window, cx);
    }
}

pub(super) fn invoke(
    page: &mut StartPage,
    token: &FocusHandle,
    item: Item,
    window: &mut Window,
    cx: &mut Context<StartPage>,
) {
    let Some(open) = &page.tab_context.open else {
        return;
    };
    if &open.focus != token
        || !open.focus.is_focused(window)
        || !owns(page, &open.opening, open.route, window)
        || !item.available(page)
    {
        return;
    }
    dismiss(page, window, cx);
    match item {
        Item::Reload => page.send(Control::Reload),
        Item::Close => {
            page.close_tab(cx);
            if page.closed {
                window.focus(&page.address_focus, cx);
            }
        }
    }
}

pub(super) fn traverse(
    page: &mut StartPage,
    previous: bool,
    window: &mut Window,
    cx: &mut Context<StartPage>,
) {
    dismiss(page, window, cx);
    if previous {
        window.focus_prev(cx);
    } else {
        window.focus_next(cx);
    }
}

pub(super) fn key(
    page: &mut StartPage,
    e: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<StartPage>,
) {
    let Some(token) = page.tab_context.focus() else {
        return;
    };
    cx.stop_propagation();
    window.prevent_default();
    let key = &e.keystroke;
    if key.key == "tab"
        && (key.modifiers == Modifiers::default() || key.modifiers == Modifiers::shift())
    {
        if !e.is_held {
            traverse(page, key.modifiers.shift, window, cx);
        }
        return;
    }
    let shortcut = if super::is_reload_shortcut(key, cfg!(target_os = "macos")) {
        Some(Item::Reload)
    } else if super::tab_shortcut(key, cfg!(target_os = "macos")) == Some(super::TabShortcut::Close)
    {
        Some(Item::Close)
    } else {
        None
    };
    if let Some(item) = shortcut {
        if !e.is_held {
            invoke(page, &token, item, window, cx);
        }
        return;
    }
    if key.modifiers != Modifiers::default() {
        return;
    }
    let current = page.tab_context.open.as_ref().unwrap().selected;
    let first = if Item::Reload.available(page) {
        Item::Reload
    } else {
        Item::Close
    };
    let next = match key.key.as_str() {
        "escape" => {
            dismiss(page, window, cx);
            return;
        }
        "enter" | "space" if !e.is_held => {
            invoke(page, &token, current, window, cx);
            return;
        }
        "home" => first,
        "end" => Item::Close,
        "down" | "up" => {
            if current == Item::Close {
                first
            } else {
                Item::Close
            }
        }
        _ => return,
    };
    page.tab_context.open.as_mut().unwrap().selected = next;
    cx.notify();
}

pub(super) fn overlay(
    page: &StartPage,
    colors: Palette,
    window: &Window,
    cx: &mut Context<StartPage>,
) -> impl IntoElement + use<> {
    let open = page.tab_context.open.as_ref().expect("menu is open");
    let rows = [Item::Reload, Item::Close]
        .into_iter()
        .filter(|item| item.available(page))
        .map(|item| {
            let token = open.focus.clone();
            let action = item.action();
            let label = action.label();
            let active = open.selected == item;
            div()
                .id(label)
                .role(Role::MenuItem)
                .aria_label(label)
                .h(px(34.))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .rounded(px(9.))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .when(active, |row| {
                    row.bg(rgb(colors.active))
                        .border_color(rgb(colors.accent))
                        .aria_active_descendant()
                })
                .hover(|style| style.bg(rgb(colors.hover)))
                .active(|style| style.bg(rgb(colors.active)))
                .on_click(cx.listener(move |page, _, window, cx| {
                    cx.stop_propagation();
                    invoke(page, &token, item, window, cx);
                }))
                .child(
                    svg()
                        .data(action.bytes())
                        .size(px(16.))
                        .text_color(rgb(colors.text)),
                )
                .child(div().flex_1().min_w_0().truncate().child(label))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(colors.secondary))
                        .child(if item == Item::Reload { "F5" } else { "Ctrl+W" }),
                )
        });
    let width = (f32::from(window.viewport_size().width) - 12.).clamp(0., 222.);
    let menu = div()
        .id(&open.focus)
        .track_focus(&open.focus)
        .role(Role::Menu)
        .aria_label("Действия с вкладкой")
        .flex()
        .flex_col()
        .w(px(width))
        .p(px(6.))
        .rounded(px(15.))
        .border_1()
        .border_color(rgb(colors.border))
        .bg(rgb(colors.surface))
        .text_color(rgb(colors.text))
        .text_size(px(13.))
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_aux_click(|_, _, cx| cx.stop_propagation())
        .children(rows);
    div()
        .id("tab-menu-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .on_click(cx.listener(|page, _, window, cx| {
            cx.stop_propagation();
            dismiss(page, window, cx);
        }))
        .on_aux_click(cx.listener(|page, _, window, cx| {
            cx.stop_propagation();
            dismiss(page, window, cx);
        }))
        .child(
            anchored()
                .position(open.anchor)
                .snap_to_window_with_margin(px(6.))
                .child(menu),
        )
}
