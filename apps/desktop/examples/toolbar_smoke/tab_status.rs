//! This desktop-only check launches no renderer and cannot open a site.
use super::*;

#[test]
#[ignore = "requires a native graphical desktop; opens only a hidden owned window"]
fn hidden_stock_row_reports_no_engine_in_both_widths() {
    use sidebar::TabActivity::{self, Unavailable, Waiting};
    let own_exe = std::env::current_exe().unwrap();
    assert!(own_exe.is_file());
    // A regular file cannot contain a child executable. This takes the genuine
    // NeverStarted path without depending on a machine's installed renderer.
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
                cx.new(|cx| {
                    let mut page = StartPage::new(TabId::new(1).unwrap(), absent, window, cx);
                    page.sidebar_preview =
                        PreviewSide::from_args(std::iter::empty::<&str>()).unwrap();
                    // The spawn was requested; no frame or exit was consumed at this point.
                    assert_eq!(page.stock_tab_activity(), Some(Waiting));
                    page
                })
            },
        );
        cx.spawn(async move |cx| {
            let handle: gpui::AnyWindowHandle = open.await.expect("own hidden test window").into();
            handle
                .update(cx, |_, window, _| window.resize(size(px(840.), px(480.))))
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            while Instant::now() < deadline {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let done =
                    handle
                        .update(cx, |view, window, cx| {
                            window.draw(cx).clear(cx);
                            let entity = view.downcast::<StartPage>().unwrap();
                            let page = entity.read(cx);
                            if page.content_surface() != ContentSurface::Unavailable {
                                return false;
                            }
                            assert!(page.registry.for_tab(page.tab).is_none());
                            assert!(page.sidebar_presentation(window).is_some_and(
                                |(side, mode)| side == PreviewSide::Left && !mode.is_rail()
                            ));
                            for rail in [true, false] {
                                history_press(window, cx, "ctrl-b", None);
                                window.draw(cx).clear(cx);
                                let page = entity.read(cx);
                                assert_eq!(
                                    page.sidebar_presentation(window)
                                        .map(|(_, mode)| mode.is_rail()),
                                    Some(rail)
                                );
                                assert_eq!(page.stock_tab_activity(), Some(Unavailable));
                                assert_eq!(
                                    TabActivity::accessible_title(
                                        &sidebar::confirmed_tab_title(&page.page_title),
                                        page.stock_tab_activity()
                                    ),
                                    "Вкладка: Нет связи с движком"
                                );
                                assert!(page.input.is_none() && page.frame.is_none());
                            }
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
    println!(
        "Aether: stock tab status followed the real missing renderer in wide and compact chrome"
    );
}
