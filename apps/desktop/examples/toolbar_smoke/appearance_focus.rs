//! Exercise only the native "Appearance" disclosure in an owned hosted window.
use super::{
    ContentSurface, EngineLaunch, StartPage, StreamRoute, TabId, bind_chrome_keys,
    density::ToolbarDensity,
    history_press,
    startup::capture::{Phase, WindowCapture},
    toolbar,
};
use gpui::{App, AppContext, Bounds, Entity, Window, WindowBounds, WindowOptions, px, size};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

const ARG: &str = "--appearance-keyboard-focus-ci";
const CAPTURE_ARG: &str = "--appearance-keyboard-focus-capture-ci";
const CAPTURE_PROOF: &str = "Aether: owned Appearance selected and Escape-restored focus captured";
const PROOF: &str = "Aether: Appearance opened on the selected density, Tab escaped, selection and Escape restored focus";

pub(super) fn try_run() -> bool {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let capture_ci = args.iter().any(|arg| arg == CAPTURE_ARG);
    if !capture_ci && !args.iter().any(|arg| arg == ARG) {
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
    let mut capture = capture_ci.then(|| FocusCapture {
        files: WindowCapture::appearance_from_hosted_ci()
            .expect("private hosted Appearance capture"),
        state: None,
    });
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
                        if let Some(probe) = &mut capture {
                            if !probe.poll(&page, window, cx) {
                                return false;
                            }
                        } else {
                            if !window.is_visible()
                                || page.read(cx).content_surface() != ContentSurface::Live
                                || page.read(cx).local_address.origin().is_none()
                            {
                                return false;
                            }
                            exercise(&page, window, cx);
                            super::appearance_theme_smoke::exercise(&page, window, cx);
                        }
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
    println!("{}", if capture_ci { CAPTURE_PROOF } else { PROOF });
    true
}

fn press(window: &mut Window, cx: &mut App, key: &'static str) {
    history_press(window, cx, key, None);
    window.refresh();
    window.draw(cx).clear(cx);
}

struct FocusCapture {
    files: WindowCapture,
    state: Option<(String, StreamRoute, Phase)>,
}

impl FocusCapture {
    fn poll(&mut self, page: &Entity<StartPage>, window: &mut Window, cx: &mut App) -> bool {
        use ToolbarDensity::Standard;

        if self.state.is_none() {
            let initial = page.read(cx);
            if !window.is_visible()
                || initial.content_surface() != ContentSurface::Live
                || initial.local_address.origin().is_none()
            {
                return false;
            }
            assert!(initial.address_focus.is_focused(window));
            assert_eq!(initial.toolbar_density, Standard);
            let address = initial.address.clone();
            let route = StreamRoute {
                binding: initial
                    .registry
                    .for_tab(initial.tab)
                    .expect("owned live stock binding"),
                epoch: initial.registry.engine_epoch(),
            };
            for key in ["tab", "tab"] {
                press(window, cx, key);
            }
            let chrome = &page.read(cx).appearance;
            assert!(!chrome.expanded && chrome.trigger.is_focused(window));
            press(window, cx, "enter");
            self.state = Some((address, route, Phase::AppearanceOpened));
        }

        let (address, route, phase) = self.state.as_mut().expect("capture binding recorded");
        let live = page.read(cx);
        assert!(live.address == *address && route.current(&live.registry, live.tab));
        assert_eq!(live.content_surface(), ContentSurface::Live);
        assert_eq!(live.toolbar_density, Standard);
        let opened = *phase == Phase::AppearanceOpened;
        assert_eq!(live.appearance.expanded, opened);
        let focus = if opened {
            live.appearance.density_focus(Standard)
        } else {
            &live.appearance.trigger
        };
        assert!(
            focus.is_focused(window),
            "Appearance lost the expected focus before capture"
        );

        let toolbar_height = live.toolbar_density.metrics().height;
        let content_top = f32::from(live.bounds.get().origin.y);
        if !self
            .files
            .appearance_checkpoint(*phase, window, toolbar_height, content_top)
            .expect("exact same-window Appearance capture acknowledgement")
        {
            return false;
        }
        if opened {
            press(window, cx, "escape");
            *phase = Phase::AppearanceRestored;
            return false;
        }
        true
    }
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

    let web = page.read(cx).focus.clone();
    let trigger = page.read(cx).appearance.trigger.clone();
    press(window, cx, "enter");
    assert!(page.read(cx).appearance.expanded && focused(Compact, window, cx));
    assert!((0..16).any(|_| {
        press(window, cx, "tab");
        web.is_focused(window)
    }));
    assert!(page.read(cx).appearance.expanded);
    press(window, cx, "shift-escape");
    assert!(page.read(cx).appearance.expanded && web.is_focused(window));
    press(window, cx, "escape");
    assert!(!page.read(cx).appearance.expanded && web.is_focused(window));
    assert_eq!(page.read(cx).toolbar_density, Compact);

    assert!((0..16).any(|_| {
        press(window, cx, "tab");
        trigger.is_focused(window)
    }));
    press(window, cx, "enter");
    assert!(page.read(cx).appearance.expanded && focused(Compact, window, cx));
    press(window, cx, "ctrl-l");
    assert!(page.read(cx).appearance.expanded && page.read(cx).address_focus.is_focused(window));
    history_press(window, cx, "x", Some("x".into()));
    assert_ne!(page.read(cx).address_value(), address);
    press(window, cx, "escape");
    assert!(!page.read(cx).appearance.expanded && web.is_focused(window));
    assert_eq!(page.read(cx).address_value(), address);
    assert_eq!(page.read(cx).toolbar_density, Compact);

    let page = page.read(cx);
    assert!(page.address == address && route.current(&page.registry, page.tab));
    assert_eq!(page.content_surface(), ContentSurface::Live);
    println!("Aether: Appearance outside Escape kept page focus and ordinary address cancellation");
}
