//! Exercise the existing Restore icon in the same owned stock history window.
use super::{
    App, FocusHandle, StartPage, StreamRoute, TabId, Window, WindowId,
    click_sidebar_probe as click_owned_point, history_press, px, retained_tab::RestoreOffer,
    toolbar::RestoreIconProbe,
};
use gpui::{ClickEvent, Entity, KeyboardButton, MouseButton};
use std::{cell::Cell, rc::Rc};

struct WindowKey {
    owner: u64,
    window: WindowId,
    tab: TabId,
    route: StreamRoute,
}

impl WindowKey {
    fn check(&self, page: &StartPage, window: &Window) {
        assert!(
            self.owner == window.window_handle().window_id().as_u64()
                && self.window == page.window_id
                && self.tab == page.tab
                && self.route.current(&page.registry, self.tab),
            "Restore must stay in the original window, tab and engine binding"
        );
    }

    fn closed_offer(&self, page: &StartPage, window: &Window) -> RestoreOffer {
        self.check(page, window);
        let state = page
            .browser
            .window(self.window)
            .expect("owned browser window");
        assert!(
            page.closed
                && state.active_tab() != Some(self.tab)
                && state.recently_closed().contains(&self.tab)
                && page.can_offer_restore()
                && page.address_focus.is_focused(window),
            "ordinary Close must retain the tab and focus the address field"
        );
        page.restore_offer
            .clone()
            .expect("retained close occurrence")
    }

    fn restored(&self, page: &StartPage, window: &Window) {
        self.check(page, window);
        let state = page
            .browser
            .window(self.window)
            .expect("owned browser window");
        assert!(
            !page.closed
                && page.browser.tab(self.tab).is_some()
                && state.active_tab() == Some(self.tab)
                && !state.recently_closed().contains(&self.tab)
                && page.restore_offer.is_none()
                && page.input.is_some()
                && page.focus.is_focused(window),
            "the existing action must restore the same retained tab and WebContent focus"
        );
    }
}

fn cycle(window: &mut Window, cx: &mut App, address: &FocusHandle) -> Vec<FocusHandle> {
    window.focus(address, cx);
    let mut stops = Vec::new();
    // Same bounded keyboard traversal as the stock history check.
    for _ in 0..16 {
        history_press(window, cx, "tab", None);
        let next = window.focused(cx).expect("a rendered toolbar focus stop");
        if &next == address {
            return stops;
        }
        assert!(
            !stops.contains(&next),
            "toolbar focus trapped away from address"
        );
        stops.push(next);
    }
    panic!("toolbar focus did not return to address");
}

pub(super) fn check(
    entity: &Entity<StartPage>,
    window: &mut Window,
    cx: &mut App,
    route: StreamRoute,
) {
    let page = entity.read(cx);
    let key = WindowKey {
        owner: window.window_handle().window_id().as_u64(),
        window: page.window_id,
        tab: page.tab,
        route,
    };
    let address = page.address_focus.clone();
    let layout = (
        window.viewport_size(),
        window.scale_factor().to_bits(),
        page.toolbar_density,
        page.page_zoom,
    );
    let observed = Rc::new(Cell::new(None));
    let callback = observed.clone();
    cx.set_global(RestoreIconProbe(Rc::new(move |event, window, cx| {
        assert!(
            callback
                .replace(Some((
                    event.clone(),
                    window.window_handle().window_id().as_u64(),
                    window.focused(cx),
                )))
                .is_none(),
            "expected exactly one accepted click from the Restore icon"
        );
    })));

    history_press(window, cx, "ctrl-w", None);
    window.draw(cx).clear(cx);
    let first = key.closed_offer(entity.read(cx), window);
    history_press(window, cx, "tab", None);
    let tab_focus = window.focused(cx).expect("Tab focus on Restore");
    assert!(tab_focus != address && window.last_input_was_keyboard());
    history_press(window, cx, "enter", None);
    let (event, owner, activated) = observed.take().expect("Restore icon handled Enter");
    let ClickEvent::Keyboard(enter) = event else {
        panic!("Restore icon did not receive a keyboard activation");
    };
    assert!(
        matches!(enter.button, KeyboardButton::Enter)
            && owner == key.owner
            && activated == Some(tab_focus),
        "Enter must activate the exact actual Tab stop in the owned window"
    );
    key.restored(entity.read(cx), window);
    // Restore remounts WebContent. Rebuild its real dispatch tree before Close.
    window.draw(cx).clear(cx);

    history_press(window, cx, "ctrl-w", None);
    window.draw(cx).clear(cx);
    let page = entity.read(cx);
    let second = key.closed_offer(page, window);
    let current = page.restore_offer.as_ref();
    let eligible = page.can_offer_restore() && !page.command_palette.is_open();
    let route_current = route.current(&page.registry, key.tab);
    assert!(
        second.permits(current, eligible, route_current)
            && !first.permits(current, eligible, route_current),
        "an older offer cannot authorize the second close of the same TabId and binding"
    );
    let enabled = cycle(window, cx, &address);
    // Withhold the sole command sender, but keep it owned and connected.
    // The real view draws its unavailable branch; no EOF or fake queue.
    let sender = entity.update(cx, |page, cx| {
        cx.notify();
        page.input.take().expect("retained sender")
    });
    window.draw(cx).clear(cx);
    let page = entity.read(cx);
    key.check(page, window);
    assert!(page.closed && !page.can_offer_restore());
    let unavailable = cycle(window, cx, &address);
    let [icon, other_stops @ ..] = enabled.as_slice() else {
        panic!("enabled Restore icon was not a Tab stop");
    };
    assert!(
        unavailable.as_slice() == other_stops && !unavailable.contains(icon),
        "unavailable Restore must be skipped without changing other Tab stops"
    );
    entity.update(cx, |page, cx| {
        assert!(page.input.replace(sender).is_none());
        cx.notify();
    });
    window.draw(cx).clear(cx);
    let page = entity.read(cx);
    key.closed_offer(page, window);
    assert!(
        layout
            == (
                window.viewport_size(),
                window.scale_factor().to_bits(),
                page.toolbar_density,
                page.page_zoom,
            ),
        "the second close must have the same toolbar layout as the real hitbox"
    );
    // GPUI reports the control's actual rendered hitbox in the keyboard click.
    // No inference from text width, spacing, or screen coordinates.
    let bounds = enter.bounds;
    let position = bounds.center();
    assert!(
        bounds.size.width > px(0.)
            && bounds.size.height > px(0.)
            && bounds.origin.x >= px(0.)
            && bounds.origin.y >= px(0.)
            && bounds.bottom_right().x <= layout.0.width
            && bounds.bottom_right().y <= layout.0.height,
        "Restore hitbox must be within the same owned GPUI viewport"
    );
    let mouse_focus = click_owned_point(window, cx, position).expect("pointer focus on Restore");
    assert!(mouse_focus != address && !window.last_input_was_keyboard());
    let (event, owner, activated) = observed.take().expect("Restore icon handled mouse click");
    let ClickEvent::Mouse(clicked) = event else {
        panic!("Restore icon did not receive a pointer activation");
    };
    assert!(
        clicked.down.button == MouseButton::Left
            && clicked.down.position == position
            && clicked.up.position == position
            && owner == key.owner
            && activated == Some(mouse_focus),
        "pointer focus and accepted click must come from the same owned Restore icon"
    );
    key.restored(entity.read(cx), window);
    cx.remove_global::<RestoreIconProbe>();
    println!(
        "Aether: stock Restore icon restored the same retained tab by Tab/Enter and click; unavailable skipped"
    );
}
