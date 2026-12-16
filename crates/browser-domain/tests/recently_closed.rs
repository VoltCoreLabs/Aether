use browser_domain::{
    BrowserCommand, BrowserError, BrowserEvent, BrowserState, ProfileId, TabId, WindowId,
    WorkspaceId,
};

fn setup() -> (BrowserState, WindowId, WindowId, TabId) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let first = WindowId::new(1).unwrap();
    let second = WindowId::new(2).unwrap();
    let tab_id = TabId::new(1).unwrap();
    state
        .dispatch(BrowserCommand::CreateProfile {
            id: profile_id,
            name: "Default".into(),
        })
        .unwrap();
    state
        .dispatch(BrowserCommand::CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Personal".into(),
        })
        .unwrap();
    for id in [first, second] {
        state
            .dispatch(BrowserCommand::OpenWindow {
                id,
                profile_id,
                workspace_id,
            })
            .unwrap();
    }
    state
        .dispatch(BrowserCommand::OpenTab {
            id: tab_id,
            window_id: first,
        })
        .unwrap();
    state
        .dispatch(BrowserCommand::CloseTab {
            window_id: first,
            tab_id,
        })
        .unwrap();
    (state, first, second, tab_id)
}

#[test]
fn restores_closed_tab_in_original_window_and_replays_event() {
    let (mut state, window_id, _, tab_id) = setup();
    let events = state
        .dispatch(BrowserCommand::RestoreClosedTab { window_id, tab_id })
        .unwrap();
    assert_eq!(
        events,
        vec![BrowserEvent::TabRestored { window_id, tab_id }]
    );
    assert_eq!(state.tab(tab_id).unwrap().window_id(), window_id);
    assert_eq!(state.window(window_id).unwrap().tabs(), &[tab_id]);
    assert_eq!(state.window(window_id).unwrap().active_tab(), Some(tab_id));
    assert!(
        state
            .window(window_id)
            .unwrap()
            .recently_closed()
            .is_empty()
    );

    let (mut replay, _, _, _) = setup();
    replay.reduce(events[0].clone()).unwrap();
    assert_eq!(state, replay);
}

#[test]
fn cannot_restore_tab_from_another_window_or_restore_it_twice() {
    let (mut state, first, second, tab_id) = setup();
    let before = state.clone();
    assert_eq!(
        state.dispatch(BrowserCommand::RestoreClosedTab {
            window_id: second,
            tab_id,
        }),
        Err(BrowserError::TabNotRecentlyClosed)
    );
    assert_eq!(state, before);

    state
        .dispatch(BrowserCommand::RestoreClosedTab {
            window_id: first,
            tab_id,
        })
        .unwrap();
    let before = state.clone();
    assert_eq!(
        state.dispatch(BrowserCommand::RestoreClosedTab {
            window_id: first,
            tab_id,
        }),
        Err(BrowserError::TabNotRecentlyClosed)
    );
    assert_eq!(state, before);
}

#[test]
fn another_window_cannot_claim_a_restorable_tab_id() {
    let (mut state, first, second, tab_id) = setup();
    let before = state.clone();
    assert_eq!(
        state.dispatch(BrowserCommand::OpenTab {
            id: tab_id,
            window_id: second,
        }),
        Err(BrowserError::DuplicateTabId)
    );
    assert_eq!(state, before);

    // Event replay must enforce the same ownership rule as dispatch.
    assert_eq!(
        state.reduce(BrowserEvent::TabOpened {
            id: tab_id,
            window_id: second,
        }),
        Err(BrowserError::DuplicateTabId)
    );
    assert_eq!(state, before);
    state
        .dispatch(BrowserCommand::RestoreClosedTab {
            window_id: first,
            tab_id,
        })
        .unwrap();
    assert_eq!(state.tab(tab_id).unwrap().window_id(), first);
}

#[test]
fn reopening_in_the_owner_window_consumes_the_closed_entry() {
    let (mut state, first, _, tab_id) = setup();
    state
        .dispatch(BrowserCommand::OpenTab {
            id: tab_id,
            window_id: first,
        })
        .unwrap();
    let window = state.window(first).unwrap();
    assert_eq!(window.active_tab(), Some(tab_id));
    assert!(window.recently_closed().is_empty());
}

#[test]
fn expired_closed_tab_ids_can_be_reused_in_another_window() {
    let (mut state, first, second, tab_id) = setup();
    // A window retains the last 20 closed tabs.
    for value in 2..=21 {
        let id = TabId::new(value).unwrap();
        state
            .dispatch(BrowserCommand::OpenTab {
                id,
                window_id: first,
            })
            .unwrap();
        state
            .dispatch(BrowserCommand::CloseTab {
                tab_id: id,
                window_id: first,
            })
            .unwrap();
    }
    let history = state.window(first).unwrap().recently_closed();
    assert_eq!(history.len(), 20);
    assert!(!history.contains(&tab_id));
    state
        .dispatch(BrowserCommand::OpenTab {
            id: tab_id,
            window_id: second,
        })
        .unwrap();
    assert_eq!(state.tab(tab_id).unwrap().window_id(), second);
}
