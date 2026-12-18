use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        ReportWindowFocus, RestoreClosedTab,
    },
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    tab_cycle::TabCycle,
};

fn setup() -> (BrowserState, WindowId, WindowId) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let first = WindowId::new(1).unwrap();
    let second = WindowId::new(2).unwrap();
    state
        .dispatch(CreateProfile {
            id: profile_id,
            name: "Default".into(),
        })
        .unwrap();
    state
        .dispatch(CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Work".into(),
        })
        .unwrap();
    for id in [first, second] {
        state
            .dispatch(OpenWindow {
                id,
                profile_id,
                workspace_id,
            })
            .unwrap();
    }
    (state, first, second)
}

#[test]
fn recency_is_bidirectional_and_does_not_reorder_a_hundred_tab_strip() {
    let (mut state, window_id, other) = setup();
    let tabs: Vec<_> = (1..=100).map(|id| TabId::new(id).unwrap()).collect();
    for &id in &tabs {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    let selected = tabs[23];
    for _ in 0..2 {
        state
            .dispatch(ActivateTab {
                window_id,
                tab_id: selected,
            })
            .unwrap();
    }
    assert_eq!(state.window(other).unwrap().tabs_by_recency().len(), 0);

    let window = state.window(window_id).unwrap();
    let expected =
        std::iter::once(selected).chain(tabs.iter().rev().copied().filter(|&tab| tab != selected));
    assert_eq!(window.tabs_by_recency().len(), 100);
    assert_eq!(window.active_tab(), Some(selected));
    assert!(window.tabs_by_recency().eq(expected.clone()));
    assert!(window.tabs_by_recency().rev().eq(expected.rev()));
    assert_eq!(window.tabs(), tabs);
}

#[test]
fn closing_and_restoring_tabs_preserves_window_local_recency_on_replay() {
    let (mut state, window_id, other) = setup();
    let [a, b, c, d] = [1, 2, 3, 4].map(|id| TabId::new(id).unwrap());
    for id in [a, b, c] {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    state
        .dispatch(OpenTab {
            id: d,
            window_id: other,
        })
        .unwrap();

    let activate = |tab_id| ActivateTab { window_id, tab_id };
    let close = |tab_id| CloseTab { window_id, tab_id };
    let restore = |tab_id| RestoreClosedTab { window_id, tab_id };
    let mut replay = state.clone();
    for (command, expected) in [
        (activate(a), &[a, c, b][..]),
        (close(b), &[a, c]),
        (close(a), &[c]),
        (restore(b), &[b, c]),
        (restore(a), &[a, b, c]),
        (close(a), &[b, c]),
        (close(b), &[c]),
        (close(c), &[]),
    ] {
        for event in state.dispatch(command).unwrap() {
            replay.reduce(event).unwrap();
        }
        let window = state.window(window_id).unwrap();
        assert_eq!(window.tabs_by_recency().collect::<Vec<_>>(), expected);
        assert_eq!(window.active_tab(), expected.first().copied());
        assert!(state.window(other).unwrap().tabs_by_recency().eq([d]));
        assert_eq!(state, replay);
    }
}

#[test]
fn cycling_previews_in_mru_order_but_only_commits_the_final_choice() {
    let (mut state, window_id, _) = setup();
    let [a, b, c] = [1, 2, 3].map(|n| TabId::new(n).unwrap());
    for id in [a, b, c] {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    state
        .dispatch(ActivateTab {
            window_id,
            tab_id: a,
        })
        .unwrap();
    state
        .dispatch(ReportWindowFocus {
            window_id,
            focused: true,
        })
        .unwrap();
    let mut before = state.clone();
    let mut cycle = TabCycle::start(&state).unwrap();
    assert_eq!(cycle.forward(), c);
    assert_eq!(cycle.forward(), b);
    assert_eq!(cycle.forward(), a);
    assert_eq!(cycle.backward(), b);
    assert_eq!(state, before);

    let command = cycle.finish(&state).unwrap();
    assert_eq!(
        command,
        ActivateTab {
            window_id,
            tab_id: b
        }
    );
    for event in state.dispatch(command).unwrap() {
        before.reduce(event).unwrap();
    }
    assert_eq!(state, before);
    let window = state.window(window_id).unwrap();
    assert!(window.tabs_by_recency().eq([b, a, c]));
    assert_eq!(window.tabs(), &[a, b, c]);
}

#[test]
fn cycling_requires_a_focused_window_and_a_distinct_live_choice() {
    let (mut state, window_id, other) = setup();
    let [a, b] = [1, 2].map(|n| TabId::new(n).unwrap());
    let focus = |window_id| ReportWindowFocus {
        window_id,
        focused: true,
    };
    state.dispatch(focus(window_id)).unwrap();
    assert!(TabCycle::start(&state).is_none());
    state.dispatch(OpenTab { id: a, window_id }).unwrap();
    assert!(TabCycle::start(&state).is_none());
    state.dispatch(OpenTab { id: b, window_id }).unwrap();
    state
        .dispatch(ReportWindowFocus {
            window_id,
            focused: false,
        })
        .unwrap();
    assert!(TabCycle::start(&state).is_none());
    state.dispatch(focus(window_id)).unwrap();

    let mut cycle = TabCycle::start(&state).unwrap();
    assert_eq!(cycle.forward(), a);
    assert_eq!(cycle.backward(), b);
    assert_eq!(cycle.finish(&state), None);

    for change in [
        focus(other),
        CloseTab {
            window_id,
            tab_id: a,
        },
        ActivateTab {
            window_id,
            tab_id: a,
        },
    ] {
        let mut live = state.clone();
        let mut cycle = TabCycle::start(&live).unwrap();
        assert_eq!(cycle.forward(), a);
        live.dispatch(change).unwrap();
        assert_eq!(cycle.finish(&live), None);
    }
}

#[test]
fn cycling_rejects_a_reopened_choice_even_when_tab_ids_and_recency_match() {
    let (mut state, window_id, _) = setup();
    let [a, b] = [1, 2].map(|n| TabId::new(n).unwrap());
    for command in [
        OpenTab { id: a, window_id },
        OpenTab { id: b, window_id },
        ActivateTab {
            window_id,
            tab_id: a,
        },
        ReportWindowFocus {
            window_id,
            focused: true,
        },
    ] {
        state.dispatch(command).unwrap();
    }

    let mut ordinary = TabCycle::start(&state).unwrap();
    assert_eq!(ordinary.forward(), b);
    assert_eq!(
        ordinary.finish(&state.clone()),
        Some(ActivateTab {
            window_id,
            tab_id: b
        })
    );
    let before = state.clone();
    let mut stale = TabCycle::start(&state).unwrap();
    assert_eq!(stale.forward(), b);

    for command in [
        CloseTab {
            window_id,
            tab_id: b,
        },
        RestoreClosedTab {
            window_id,
            tab_id: b,
        },
        ActivateTab {
            window_id,
            tab_id: a,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    // The replayable state and numeric MRU agree, but B has a new opening.
    assert_eq!(state, before);
    assert_eq!(stale.finish(&state), None);
    assert_eq!(state, before);

    let mut fresh = TabCycle::start(&state).unwrap();
    assert_eq!(fresh.forward(), b);
    assert_eq!(
        fresh.finish(&state),
        Some(ActivateTab {
            window_id,
            tab_id: b
        })
    );
}
