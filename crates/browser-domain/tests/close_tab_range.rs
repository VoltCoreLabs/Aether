use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CloseTabRange, CreateProfile, CreateWorkspace, MoveTab, OpenTab,
        OpenWindow, ReportWindowFocus, RestoreClosedTab, SetSplit,
    },
    BrowserError::{
        self, InvalidTabRange, TabNotFound, TabNotInWindow, TabNotRecentlyClosed, WindowNotFound,
    },
    BrowserEvent::TabRangeClosed,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    split::{Axis, Split},
};

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn setup(count: u64) -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        let id = window(n);
        let profile_id = ProfileId::new(n).unwrap();
        let workspace_id = WorkspaceId::new(n).unwrap();
        for command in [
            CreateProfile {
                id: profile_id,
                name: "Profile".into(),
            },
            CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Space".into(),
            },
            OpenWindow {
                id,
                profile_id,
                workspace_id,
            },
        ] {
            state.dispatch(command).unwrap();
        }
        let ids = if n == 1 { 1..=count } else { 101..=102 };
        for id in ids.map(tab) {
            state
                .dispatch(OpenTab {
                    id,
                    window_id: window(n),
                })
                .unwrap();
        }
    }
    state
        .dispatch(ReportWindowFocus {
            window_id: window(1),
            focused: true,
        })
        .unwrap();
    state
}

fn split_and_choose(state: &mut BrowserState, tabs: [u64; 2], focus: &[u64]) {
    let window_id = window(1);
    let split = Split::new(tabs.map(tab), Axis::Horizontal, 60).unwrap();
    state
        .dispatch(SetSplit {
            window_id,
            split: Some(split),
        })
        .unwrap();
    for &n in focus {
        state
            .dispatch(ActivateTab {
                window_id,
                tab_id: tab(n),
            })
            .unwrap();
    }
}

fn close(state: &mut BrowserState, tabs: Vec<TabId>) {
    let window_id = window(1);
    let mut replay = state.clone();
    let events = state
        .dispatch(CloseTabRange {
            window_id,
            tabs: tabs.clone(),
        })
        .unwrap();
    assert_eq!(events, vec![TabRangeClosed { window_id, tabs }]);
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(*state, replay);
}

fn assert_rejected(state: &BrowserState, window_id: WindowId, ids: &[u64], expected: BrowserError) {
    let tabs: Vec<_> = ids.iter().copied().map(tab).collect();
    let mut attempted = state.clone();
    assert_eq!(
        attempted.dispatch(CloseTabRange {
            window_id,
            tabs: tabs.clone()
        }),
        Err(expected)
    );
    assert_eq!(&attempted, state);
    assert_eq!(
        attempted.reduce(TabRangeClosed { window_id, tabs }),
        Err(expected)
    );
    assert_eq!(&attempted, state);
}

#[test]
fn closing_the_inactive_pane_preserves_surviving_focus_and_mru() {
    let mut state = setup(6);
    split_and_choose(&mut state, [1, 5], &[5]);
    let original = state.clone();
    close(&mut state, [1, 2].map(tab).to_vec());

    let first = state.window(window(1)).unwrap();
    assert_eq!(first.tabs(), [3, 4, 5, 6].map(tab));
    assert_eq!(first.active_tab(), Some(tab(5)));
    assert_eq!(first.split(), None);
    assert_eq!(first.recently_closed(), [2, 1].map(tab));
    assert!(
        first.tabs_by_recency().eq(original
            .window(window(1))
            .unwrap()
            .tabs_by_recency()
            .filter(|&id| id != tab(1) && id != tab(2)))
    );
    assert_eq!(state.focused_window(), Some(window(1)));
    assert_eq!(state.window(window(2)), original.window(window(2)));
    assert_eq!(state.tab(tab(101)), original.tab(tab(101)));
}

#[test]
fn the_active_pane_prefers_a_live_sibling_then_ordinary_surviving_mru() {
    for (pair, fallback) in [([2, 6], 6), ([2, 3], 4)] {
        let mut state = setup(6);
        split_and_choose(&mut state, pair, &[4, 2]);
        close(&mut state, [2, 3].map(tab).to_vec());
        let first = state.window(window(1)).unwrap();
        assert_eq!(first.tabs(), [1, 4, 5, 6].map(tab));
        assert_eq!(first.active_tab(), Some(tab(fallback)));
        assert_eq!(first.split(), None);
        assert!(state.tab(tab(2)).is_none());
        assert!(state.tab(tab(3)).is_none());
    }
}

#[test]
fn invalid_command_and_replay_leave_both_windows_intact() {
    let mut state = setup(6);
    split_and_choose(&mut state, [2, 3], &[2]);
    for (window_id, ids, expected) in [
        (window(1), &[][..], InvalidTabRange),
        (window(1), &[2, 2], InvalidTabRange),
        (window(1), &[2, 4], InvalidTabRange),
        (window(1), &[3, 2], InvalidTabRange),
        (window(1), &[2, 99], TabNotFound),
        (window(1), &[2, 101], TabNotInWindow),
        (window(2), &[2], TabNotInWindow),
        (window(3), &[2], WindowNotFound),
    ] {
        assert_rejected(&state, window_id, ids, expected);
    }
}

#[test]
fn an_inserted_neighbor_rejects_the_captured_ids_but_an_intact_shift_does_not() {
    let state = setup(6);
    let window_id = window(1);
    let ids = state
        .window(window_id)
        .unwrap()
        .tab_range(tab(2), tab(4))
        .unwrap()
        .to_vec();
    let mut inserted = state.clone();
    inserted
        .dispatch(MoveTab {
            window_id,
            tab_id: tab(6),
            before: Some(tab(3)),
        })
        .unwrap();
    assert!(inserted.window(window_id).unwrap().tabs().contains(&tab(6)));
    assert_rejected(&inserted, window_id, &[2, 3, 4], InvalidTabRange);

    let mut shifted = state;
    shifted
        .dispatch(MoveTab {
            window_id,
            tab_id: tab(1),
            before: None,
        })
        .unwrap();
    assert_eq!(shifted.window(window_id).unwrap().tabs()[0], tab(2));
    close(&mut shifted, ids);
    assert_eq!(
        shifted.window(window_id).unwrap().tabs(),
        [5, 6, 1].map(tab)
    );
}

#[test]
fn history_is_bounded_and_closing_every_tab_keeps_the_window_open() {
    let mut state = setup(30);
    let window_id = window(1);
    for id in [30, 29].map(tab) {
        state
            .dispatch(CloseTab {
                window_id,
                tab_id: id,
            })
            .unwrap();
    }
    close(&mut state, (1..=25).map(tab).collect());
    let first = state.window(window_id).unwrap();
    assert!(
        first
            .recently_closed()
            .iter()
            .copied()
            .eq((6..=25).rev().map(tab))
    );
    assert_eq!(
        state.dispatch(RestoreClosedTab {
            window_id,
            tab_id: tab(5)
        }),
        Err(TabNotRecentlyClosed)
    );
    state
        .dispatch(RestoreClosedTab {
            window_id,
            tab_id: tab(25),
        })
        .unwrap();
    assert_eq!(state.window(window_id).unwrap().active_tab(), Some(tab(25)));
    close(&mut state, [26, 27, 28, 25].map(tab).to_vec());

    let empty = state.window(window_id).unwrap();
    assert!(empty.tabs().is_empty());
    assert_eq!(empty.active_tab(), None);
    assert_eq!(empty.recently_closed().len(), 20);
    assert_eq!(&empty.recently_closed()[..4], &[25, 28, 27, 26].map(tab));
    assert_eq!(state.focused_window(), Some(window_id));
}

#[test]
fn a_single_tab_range_matches_an_ordinary_close() {
    let mut state = setup(6);
    split_and_choose(&mut state, [2, 6], &[4, 2]);
    let mut single = state.clone();
    single
        .dispatch(CloseTab {
            window_id: window(1),
            tab_id: tab(2),
        })
        .unwrap();
    close(&mut state, vec![tab(2)]);
    assert_eq!(state, single);
}
