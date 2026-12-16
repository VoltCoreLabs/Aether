use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        RestoreClosedTab,
    },
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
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
