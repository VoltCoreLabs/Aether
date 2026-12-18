use browser_domain::{
    BrowserCommand::{
        CloseTab, CreateProfile, CreateWorkspace, MoveTab, OpenTab, OpenWindow, RestoreClosedTab,
    },
    BrowserError::{InvalidTabRange, TabNotInWindow},
    BrowserEvent::TabRangeMoved,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
};

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn setup() -> (BrowserState, BrowserState, WindowId, WindowId) {
    let (mut state, mut replay) = (BrowserState::default(), BrowserState::default());
    let [first, other] = [1, 2].map(|n| WindowId::new(n).unwrap());
    for window in [first, other] {
        let n = window.get();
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
                name: "Workspace".into(),
            },
            OpenWindow {
                id: window,
                profile_id,
                workspace_id,
            },
        ] {
            for event in state.dispatch(command).unwrap() {
                replay.reduce(event).unwrap();
            }
        }
    }
    for n in 1..=5 {
        let window_id = if n == 5 { other } else { first };
        for event in state
            .dispatch(OpenTab {
                id: tab(n),
                window_id,
            })
            .unwrap()
        {
            replay.reduce(event).unwrap();
        }
    }
    assert_eq!(state, replay);
    (state, replay, first, other)
}

#[test]
fn the_same_openings_can_move_on_a_transaction_clone() {
    let (state, mut replay, first, _) = setup();
    let captured = state.capture_tab_range(first, tab(3), tab(2)).unwrap();
    let mut transaction = state.clone();
    let events = captured
        .move_before(&mut transaction, first, Some(tab(1)))
        .unwrap();
    assert_eq!(
        events,
        vec![TabRangeMoved {
            window_id: first,
            tabs: vec![tab(2), tab(3)],
            before: Some(tab(1))
        }]
    );
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(transaction, replay);
    assert_eq!(
        transaction.window(first).unwrap().tabs(),
        &[tab(2), tab(3), tab(1), tab(4)]
    );
    assert_eq!(
        state.window(first).unwrap().tabs(),
        &[tab(1), tab(2), tab(3), tab(4)]
    );
}

#[test]
fn restoring_the_same_numeric_id_needs_a_fresh_capture() {
    let (mut state, _, first, _) = setup();
    let captured = state.capture_tab_range(first, tab(3), tab(4)).unwrap();
    let original_strip = state.window(first).unwrap().tabs().to_vec();
    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: tab(4),
        })
        .unwrap();
    let closed = state.clone();
    assert_eq!(
        captured.move_before(&mut state, first, Some(tab(1))),
        Err(InvalidTabRange)
    );
    assert_eq!(state, closed);
    state
        .dispatch(RestoreClosedTab {
            window_id: first,
            tab_id: tab(4),
        })
        .unwrap();
    assert_eq!(state.window(first).unwrap().tabs(), original_strip);
    let restored = state.clone();
    assert_eq!(
        captured.move_before(&mut state, first, Some(tab(1))),
        Err(InvalidTabRange)
    );
    assert_eq!(state, restored);

    state
        .capture_tab_range(first, tab(3), tab(4))
        .unwrap()
        .move_before(&mut state, first, Some(tab(1)))
        .unwrap();
    assert_eq!(
        state.window(first).unwrap().tabs(),
        &[tab(3), tab(4), tab(1), tab(2)]
    );
}

#[test]
fn matching_replay_ids_and_other_windows_do_not_authorize_a_move() {
    let (mut state, mut replay, first, other) = setup();
    assert!(state.capture_tab_range(first, tab(2), tab(5)).is_none());
    let captured = state.capture_tab_range(first, tab(2), tab(3)).unwrap();
    let before = state.clone();
    assert_eq!(
        captured.move_before(&mut replay, first, None),
        Err(InvalidTabRange)
    );
    assert_eq!(replay, before);
    assert_eq!(
        captured.move_before(&mut state, other, None),
        Err(InvalidTabRange)
    );
    assert_eq!(state, before);
    assert_eq!(
        captured.move_before(&mut state, first, Some(tab(5))),
        Err(TabNotInWindow)
    );
    assert_eq!(state, before);
}

#[test]
fn a_shifted_intact_range_remains_valid_but_an_inserted_neighbor_does_not() {
    let (mut state, _, first, _) = setup();
    let captured = state.capture_tab_range(first, tab(2), tab(3)).unwrap();
    let mut intact = state.clone();
    intact
        .dispatch(MoveTab {
            window_id: first,
            tab_id: tab(4),
            before: Some(tab(2)),
        })
        .unwrap();
    captured
        .move_before(&mut intact, first, Some(tab(1)))
        .unwrap();
    assert_eq!(
        intact.window(first).unwrap().tabs(),
        &[tab(2), tab(3), tab(1), tab(4)]
    );

    state
        .dispatch(MoveTab {
            window_id: first,
            tab_id: tab(4),
            before: Some(tab(3)),
        })
        .unwrap();
    let before = state.clone();
    assert_eq!(
        captured.move_before(&mut state, first, None),
        Err(InvalidTabRange)
    );
    assert_eq!(state, before);
}
