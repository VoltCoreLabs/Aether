use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        RestoreClosedTab, SetSplit,
    },
    BrowserError::{TabNotFound, TabNotInWindow, WindowNotFound},
    BrowserEvent::SplitSet,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    split::{Axis, Split},
};

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn setup() -> (BrowserState, WindowId) {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        let profile_id = ProfileId::new(n).unwrap();
        let workspace_id = WorkspaceId::new(n).unwrap();
        let window_id = WindowId::new(n).unwrap();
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
                id: window_id,
                profile_id,
                workspace_id,
            },
        ] {
            state.dispatch(command).unwrap();
        }
        let tabs = if n == 1 { 1..=4 } else { 5..=5 };
        for id in tabs {
            state
                .dispatch(OpenTab {
                    id: tab(id),
                    window_id,
                })
                .unwrap();
        }
    }
    (state, WindowId::new(1).unwrap())
}

#[test]
fn resize_swap_and_unsplit_replay_without_reordering_or_activating_tabs() {
    let (mut state, window_id) = setup();
    let mut replay = state.clone();
    let initial = state.clone();
    let original = Split::new([tab(1), tab(4)], Axis::Horizontal, 60).unwrap();
    let resized = original.resized(35).unwrap();
    let swapped = resized.swapped();
    assert_eq!(swapped.tabs(), [tab(4), tab(1)]);
    assert_eq!(swapped.first_percent(), 35);
    assert_eq!(swapped.axis(), Axis::Horizontal);
    for split in [Some(original), Some(resized), Some(swapped), None] {
        let events = state.dispatch(SetSplit { window_id, split }).unwrap();
        assert_eq!(events, vec![SplitSet { window_id, split }]);
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        let window = state.window(window_id).unwrap();
        assert_eq!(window.split(), split);
        assert_eq!(window.active_tab(), Some(tab(4)));
        assert_eq!(window.tabs(), initial.window(window_id).unwrap().tabs());
    }
    assert_eq!(state, initial);
}

#[test]
fn closing_either_pane_collapses_to_the_survivor_without_reviving_a_closed_split() {
    for active in [tab(1), tab(4)] {
        let (mut state, window_id) = setup();
        let split = Split::new([tab(1), tab(4)], Axis::Vertical, 50).unwrap();
        state
            .dispatch(SetSplit {
                window_id,
                split: Some(split),
            })
            .unwrap();
        state
            .dispatch(CloseTab {
                window_id,
                tab_id: tab(2),
            })
            .unwrap();
        assert_eq!(state.window(window_id).unwrap().split(), Some(split));
        // Tab 3 is newer than the surviving pane in the ordinary MRU.
        for tab_id in [tab(3), active] {
            state.dispatch(ActivateTab { window_id, tab_id }).unwrap();
        }
        let mut replay = state.clone();
        let events = state
            .dispatch(CloseTab {
                window_id,
                tab_id: active,
            })
            .unwrap();
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        let window = state.window(window_id).unwrap();
        assert_eq!(window.split(), None);
        let survivor = if active == tab(1) { tab(4) } else { tab(1) };
        assert_eq!(window.active_tab(), Some(survivor));
        state
            .dispatch(RestoreClosedTab {
                window_id,
                tab_id: active,
            })
            .unwrap();
        assert_eq!(state.window(window_id).unwrap().split(), None);
    }
}

#[test]
fn an_unfocused_split_collapses_without_stealing_focus_from_another_tab() {
    let (mut state, window_id) = setup();
    let split = Split::new([tab(1), tab(2)], Axis::Vertical, 50).unwrap();
    state
        .dispatch(SetSplit {
            window_id,
            split: Some(split),
        })
        .unwrap();
    state
        .dispatch(CloseTab {
            window_id,
            tab_id: tab(2),
        })
        .unwrap();
    let window = state.window(window_id).unwrap();
    assert_eq!(window.split(), None);
    assert_eq!(window.active_tab(), Some(tab(4)));
}

#[test]
fn invalid_shares_duplicates_and_foreign_or_missing_tabs_never_replace_a_split() {
    let (mut state, window_id) = setup();
    let split = Split::new([tab(1), tab(4)], Axis::Vertical, 50).unwrap();
    assert!(Split::new([tab(1), tab(1)], Axis::Vertical, 50).is_none());
    for invalid in [0, 100, 255] {
        assert!(split.resized(invalid).is_none());
    }
    state
        .dispatch(SetSplit {
            window_id,
            split: Some(split),
        })
        .unwrap();
    state
        .dispatch(CloseTab {
            window_id,
            tab_id: tab(3),
        })
        .unwrap();
    let before = state.clone();
    for (window_id, tabs, error) in [
        (window_id, [1, 3], TabNotFound),
        (window_id, [5, 1], TabNotInWindow),
        (window_id, [1, 5], TabNotInWindow),
        (WindowId::new(9).unwrap(), [1, 4], WindowNotFound),
    ] {
        let split = Split::new(tabs.map(tab), Axis::Vertical, 50);
        assert_eq!(state.dispatch(SetSplit { window_id, split }), Err(error));
        assert_eq!(state, before);
        assert_eq!(state.reduce(SplitSet { window_id, split }), Err(error));
        assert_eq!(state, before);
    }
}
