//! Exercise the real session-local chrome theme chooser without touching the OS theme.
use super::*;

fn press(window: &mut Window, cx: &mut App, key: &'static str) {
    history_press(window, cx, key, None);
    window.draw(cx).clear(cx);
}

pub(super) fn exercise(page: &gpui::Entity<StartPage>, window: &mut Window, cx: &mut App) {
    let original = page.read(cx).theme;
    let address = page.read(cx).address.clone();
    let route = page.read(cx).registry.for_tab(page.read(cx).tab);
    let density = page.read(cx).toolbar_density;
    let initial_surface = page.read(cx).content_surface();
    let system = window.appearance();
    for (target, shortcut) in [
        (Theme::DarkLavender, "end"),
        (Theme::Dark, "left"),
        (Theme::Light, "home"),
        (Theme::LightLavender, "right"),
        (Theme::System, "home"),
        (original, "tab"),
    ] {
        let trigger = page.read(cx).appearance.trigger.clone();
        window.focus(&trigger, cx);
        press(window, cx, "enter");
        assert!(
            page.read(cx)
                .appearance
                .density_focus(density)
                .is_focused(window)
        );
        let themes = page.read(cx).appearance.themes.trigger.clone();
        assert!((0..7).any(|_| {
            press(window, cx, "tab");
            themes.is_focused(window)
        }));
        press(window, cx, "enter");
        let p = page.read(cx);
        assert!(p.appearance.themes.choice(p.theme).is_focused(window));
        let target_focus = p.appearance.themes.choice(target).clone();
        let previous = p.theme;
        if shortcut != "tab" {
            press(window, cx, shortcut);
            if shortcut == "home" && target == Theme::Light {
                press(window, cx, "down");
            }
            assert!(target_focus.is_focused(window));
            assert_eq!(
                page.read(cx).theme,
                previous,
                "focus alone must not apply a palette"
            );
        }
        assert!((0..7).any(|_| {
            if target_focus.is_focused(window) {
                true
            } else {
                press(window, cx, "tab");
                target_focus.is_focused(window)
            }
        }));
        press(window, cx, "space");
        let p = page.read(cx);
        assert_eq!(p.theme, target);
        assert!(!p.appearance.expanded && trigger.is_focused(window));
        assert_eq!(p.toolbar_density, density);
        assert_eq!(p.address, address);
        assert_eq!(p.registry.for_tab(p.tab), route);
        assert_eq!(p.content_surface(), initial_surface);
        assert_eq!(window.appearance(), system);
    }
    press(window, cx, "enter");
    let themes = page.read(cx).appearance.themes.trigger.clone();
    assert!((0..7).any(|_| {
        press(window, cx, "tab");
        themes.is_focused(window)
    }));
    press(window, cx, "enter");
    // End positions the last mode; the following keyboard stop is the real Back button.
    press(window, cx, "end");
    press(window, cx, "tab");
    press(window, cx, "enter");
    assert!(page.read(cx).appearance.expanded && themes.is_focused(window));
    assert_eq!(page.read(cx).theme, original);
    press(window, cx, "enter");
    press(window, cx, "escape");
    assert!(
        !page.read(cx).appearance.expanded && page.read(cx).appearance.trigger.is_focused(window)
    );
    assert_eq!(page.read(cx).theme, original);
    println!("Aether: stock window theme choice, system mode, Escape and unchanged page passed");
}

#[cfg(test)]
#[test]
#[ignore = "requires a native graphical desktop; opens only a hidden owned window"]
fn hidden_theme_works_without_a_renderer() {
    // A verified regular file cannot also contain an executable child path.
    // The true NeverStarted branch leaves chrome usable, with no producer and no network.
    let own_exe = std::env::current_exe().unwrap();
    assert!(own_exe.is_file());
    let absent = own_exe.join("no-renderer");
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        let open = cx.open_window(
            WindowOptions {
                show: false,
                focus: false,
                ..Default::default()
            },
            move |window, cx| {
                window.resize(size(px(840.), px(480.)));
                cx.new(|cx| StartPage::new(TabId::new(1).unwrap(), absent, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            let handle: gpui::AnyWindowHandle =
                open.await.expect("own hidden chrome window").into();
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let done = handle
                    .update(cx, |view, window, cx| {
                        window.draw(cx).clear(cx);
                        let page = view.downcast::<StartPage>().unwrap();
                        if page.read(cx).content_surface() != ContentSurface::Unavailable {
                            return false;
                        }
                        exercise(&page, window, cx);
                        true
                    })
                    .unwrap();
                if done {
                    finished.set(true);
                    break;
                }
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(passed.get());
}
