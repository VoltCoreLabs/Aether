//! Exercise only the native "Appearance" disclosure in an owned hosted window.
use super::{
    ContentSurface, EngineLaunch, StartPage, StreamRoute, TabId, bind_chrome_keys,
    density::ToolbarDensity, history_press, toolbar,
};
use gpui::{App, AppContext, Bounds, Entity, Window, WindowBounds, WindowOptions, px, size};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const ARG: &str = "--appearance-keyboard-focus-ci";
const PROOF: &str = "Aether: Appearance opened on the selected density, Tab escaped, selection and Escape restored focus";

pub(super) fn try_run() -> bool {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.iter().any(|arg| arg == ARG) {
        return false;
    }
    let platform = if cfg!(windows) { "Windows" } else { "Linux" };
    assert!(
        args.len() == 1
            && cfg!(any(windows, target_os = "linux"))
            && std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
            && std::env::var("RUNNER_OS").as_deref() == Ok(platform)
            && std::env::var("AETHER_TOOLBAR_DENSITY").as_deref() == Ok("standard")
            && ["AETHER_ENGINE_HOST", "AETHER_WEBVIEW"]
                .iter()
                .all(|name| std::env::var_os(name).is_none()),
        "Appearance focus probe requires a hosted Windows/Linux window and the stock host"
    );
    let executable = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../engine-host/target/debug")
        .join(format!(
            "aether-engine-host{}",
            std::env::consts::EXE_SUFFIX
        ))
        .canonicalize()
        .expect("built default Servo host");
    assert!(executable.is_file());
    let host = EngineLaunch {
        executable,
        report_history: false,
    };
    let passed = Rc::new(Cell::new(false));
    let finished = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        bind_chrome_keys(cx);
        toolbar::initialize_motion(cx);
        let options = WindowOptions {
            show: true,
            focus: true,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(640.), px(480.)),
                cx,
            ))),
            ..WindowOptions::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            cx.new(|cx| StartPage::new(TabId::new(1).unwrap(), host, window, cx))
        });
        cx.spawn(async move |cx| {
            let handle = open.await.expect("owned Appearance window");
            let page = handle.entity(cx).expect("live Appearance entity");
            let deadline = Instant::now() + Duration::from_secs(18);
            while Instant::now() < deadline {
                let ready = cx
                    .update_window(handle.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                        if !window.is_visible()
                            || page.read(cx).content_surface() != ContentSurface::Live
                            || page.read(cx).local_origin.is_none()
                        {
                            return false;
                        }
                        exercise(&page, window, cx);
                        window.remove_window();
                        true
                    })
                    .expect("update the owned Appearance window");
                if ready {
                    finished.set(true);
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
            }
            cx.update(|app| app.quit());
        })
        .detach();
    });
    assert!(
        passed.get(),
        "native Appearance focus probe did not complete"
    );
    println!("{PROOF}");
    true
}

fn press(window: &mut Window, cx: &mut App, key: &'static str) {
    history_press(window, cx, key, None);
    window.refresh();
    window.draw(cx).clear(cx);
}

fn exercise(page: &Entity<StartPage>, window: &mut Window, cx: &mut App) {
    use ToolbarDensity::{Airy, Compact, Standard};
    let address = page.read(cx).address.clone();
    let route = StreamRoute {
        binding: page
            .read(cx)
            .registry
            .for_tab(page.read(cx).tab)
            .expect("original live stock binding"),
        epoch: page.read(cx).registry.engine_epoch(),
    };
    let focused = |density, window: &Window, cx: &App| {
        let page = page.read(cx);
        page.appearance.density_focus(density).is_focused(window)
    };
    let check_closed = |density, window: &Window, cx: &App| {
        let page = page.read(cx);
        assert!(!page.appearance.expanded && page.appearance.trigger.is_focused(window));
        assert_eq!(page.toolbar_density, density);
    };

    assert!(page.read(cx).address_focus.is_focused(window));
    press(window, cx, "tab");
    press(window, cx, "tab");
    check_closed(Standard, window, cx);

    press(window, cx, "enter");
    assert!(page.read(cx).appearance.expanded && focused(Standard, window, cx));
    for (key, focus) in [("shift-tab", Compact), ("tab", Standard), ("tab", Airy)] {
        press(window, cx, key);
        assert!(focused(focus, window, cx));
        assert_eq!(page.read(cx).toolbar_density, Standard);
    }
    press(window, cx, "tab");
    assert!(window.focused(cx).is_some());
    assert!(
        [Compact, Standard, Airy]
            .into_iter()
            .all(|d| !focused(d, window, cx))
    );
    assert!(page.read(cx).appearance.expanded);
    press(window, cx, "shift-tab");
    assert!(focused(Airy, window, cx));
    press(window, cx, "escape");
    check_closed(Standard, window, cx);

    press(window, cx, "space");
    assert!(focused(Standard, window, cx));
    press(window, cx, "shift-tab");
    assert!(focused(Compact, window, cx));
    assert_eq!(page.read(cx).toolbar_density, Standard);
    press(window, cx, "space");
    check_closed(Compact, window, cx);

    press(window, cx, "enter");
    assert!(focused(Compact, window, cx));
    press(window, cx, "escape");
    check_closed(Compact, window, cx);

    let page = page.read(cx);
    assert!(page.address == address && route.current(&page.registry, page.tab));
    assert_eq!(page.content_surface(), ContentSurface::Live);
}
