use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, MoveTab, MoveTabRange, OpenTab,
        OpenWindow, ReportWindowFocus, SetSplit,
    },
    BrowserError::{InvalidTabRange, TabNotFound, TabNotInWindow, WindowNotFound},
    BrowserEvent::TabRangeMoved,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    split::{Axis, Split},
};

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn setup() -> (BrowserState, WindowId, WindowId) {
    let mut state = BrowserState::default();
    let [first, other] = [1, 2].map(|n| WindowId::new(n).unwrap());
    for id in [first, other] {
        let n = id.get();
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
    }
    for n in 1..=7 {
        let window_id = if n == 7 { other } else { first };
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id,
            })
            .unwrap();
    }
    for command in [
        CloseTab {
            window_id: first,
            tab_id: tab(6),
        },
        ActivateTab {
            window_id: first,
            tab_id: tab(2),
        },
        SetSplit {
            window_id: first,
            split: Split::new([tab(4), tab(2)], Axis::Horizontal, 60),
        },
        ReportWindowFocus {
            window_id: first,
            focused: true,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    (state, first, other)
}

#[test]
fn every_contiguous_range_matches_a_list_move_and_preserves_window_state_on_replay() {
    let (initial, window_id, other) = setup();
    let original = initial.window(window_id).unwrap();
    let order = original.tabs();
    for start in 0..order.len() {
        for end in start..order.len() {
            let selected = original.tab_range(order[end], order[start]).unwrap();
            for before in order.iter().copied().map(Some).chain([None]) {
                let mut expected = order.to_vec();
                if !before.is_some_and(|id| selected.contains(&id)) {
                    expected.retain(|id| !selected.contains(id));
                    let at = expected
                        .iter()
                        .position(|&id| Some(id) == before)
                        .unwrap_or(expected.len());
                    expected.splice(at..at, selected.iter().copied());
                }
                let mut state = initial.clone();
                let mut replay = initial.clone();
                let command = MoveTabRange {
                    window_id,
                    tabs: selected.to_vec(),
                    before,
                };
                let events = state.dispatch(command.clone()).unwrap();
                assert_eq!(
                    events,
                    vec![TabRangeMoved {
                        window_id,
                        tabs: selected.to_vec(),
                        before
                    }]
                );
                for event in events {
                    replay.reduce(event).unwrap();
                }
                assert_eq!(state, replay);
                let current = state.window(window_id).unwrap();
                assert_eq!(current.tabs(), expected);
                assert_eq!(current.active_tab(), original.active_tab());
                assert!(current.tabs_by_recency().eq(original.tabs_by_recency()));
                assert_eq!(current.recently_closed(), original.recently_closed());
                assert_eq!(current.split(), original.split());
                assert_eq!(state.focused_window(), initial.focused_window());
                assert_eq!(state.window(other), initial.window(other));
                state.dispatch(command).unwrap();
                assert_eq!(state, replay);
            }
        }
    }
}

#[test]
fn a_changed_selection_never_picks_up_intervening_tabs() {
    let (mut state, window_id, _) = setup();
    let tabs = state
        .window(window_id)
        .unwrap()
        .tab_range(tab(2), tab(4))
        .unwrap()
        .to_vec();
    state
        .dispatch(MoveTab {
            window_id,
            tab_id: tab(5),
            before: Some(tab(3)),
        })
        .unwrap();
    let before = state.clone();
    assert_eq!(
        state.dispatch(MoveTabRange {
            window_id,
            tabs: tabs.clone(),
            before: None
        }),
        Err(InvalidTabRange)
    );
    assert_eq!(state, before);
    assert_eq!(
        state.reduce(TabRangeMoved {
            window_id,
            tabs,
            before: None
        }),
        Err(InvalidTabRange)
    );
    assert_eq!(state, before);
}

#[test]
fn invalid_ranges_owners_and_anchors_are_atomic_for_commands_and_events() {
    let (mut state, first, _) = setup();
    let initial = state.clone();
    for (window_id, tabs, before, error) in [
        (first, vec![], None, InvalidTabRange),
        (first, vec![2, 2], None, InvalidTabRange),
        (first, vec![3, 2], None, InvalidTabRange),
        (first, vec![2, 4], None, InvalidTabRange),
        (first, vec![5, 7], None, InvalidTabRange),
        (first, vec![7], None, TabNotInWindow),
        (first, vec![6], None, TabNotFound),
        (first, vec![1, 2], Some(7), TabNotInWindow),
        (first, vec![1, 2], Some(8), TabNotFound),
        (WindowId::new(9).unwrap(), vec![1, 2], None, WindowNotFound),
    ] {
        let tabs: Vec<_> = tabs.into_iter().map(tab).collect();
        let before = before.map(tab);
        assert_eq!(
            state.dispatch(MoveTabRange {
                window_id,
                tabs: tabs.clone(),
                before
            }),
            Err(error)
        );
        assert_eq!(state, initial);
        assert_eq!(
            state.reduce(TabRangeMoved {
                window_id,
                tabs,
                before
            }),
            Err(error)
        );
        assert_eq!(state, initial);
    }
}
