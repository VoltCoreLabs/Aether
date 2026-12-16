use browser_domain::{
    BrowserCommand::{
        CloseTab, CreateProfile, CreateTab, CreateWorkspace, OpenTab, OpenWindow, RestoreClosedTab,
    },
    BrowserError,
    BrowserEvent::TabOpened,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
};

fn setup() -> (BrowserState, WindowId, WindowId) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let first = WindowId::new(1).unwrap();
    let second = WindowId::new(2).unwrap();
    for command in [
        CreateProfile {
            id: profile_id,
            name: "Default".into(),
        },
        CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Work".into(),
        },
        OpenWindow {
            id: first,
            profile_id,
            workspace_id,
        },
        OpenWindow {
            id: second,
            profile_id,
            workspace_id,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    (state, first, second)
}

#[test]
fn automatic_ids_span_windows_and_replay_through_close_and_restore() {
    let (mut state, first, second) = setup();
    let mut replay = state.clone();
    let [a, b, c] = [1, 2, 3].map(|n| TabId::new(n).unwrap());
    for command in [
        CreateTab { window_id: first },
        CloseTab {
            window_id: first,
            tab_id: a,
        },
        CreateTab { window_id: second },
        RestoreClosedTab {
            window_id: first,
            tab_id: a,
        },
    ] {
        for event in state.dispatch(command).unwrap() {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
    }
    assert_eq!(state.window(first).unwrap().active_tab(), Some(a));
    assert_eq!(state.window(second).unwrap().tabs(), &[b]);
    for model in [&mut state, &mut replay] {
        assert_eq!(
            model.dispatch(CreateTab { window_id: first }).unwrap(),
            vec![TabOpened {
                id: c,
                window_id: first
            }]
        );
    }
    assert_eq!(state, replay);
}

#[test]
fn manual_ids_raise_the_floor_even_after_closed_history_expires() {
    let (mut state, window_id, other) = setup();
    let high = TabId::new(100).unwrap();
    for n in std::iter::once(100).chain(1..=20) {
        let id = TabId::new(n).unwrap();
        state.dispatch(OpenTab { id, window_id }).unwrap();
        state
            .dispatch(CloseTab {
                window_id,
                tab_id: id,
            })
            .unwrap();
    }
    assert!(
        !state
            .window(window_id)
            .unwrap()
            .recently_closed()
            .contains(&high)
    );
    state.dispatch(CreateTab { window_id: other }).unwrap();
    assert_eq!(state.window(other).unwrap().active_tab(), TabId::new(101));
}

#[test]
fn rejected_automatic_and_manual_opens_do_not_advance_the_allocator() {
    let (mut state, first, _) = setup();
    let before = state.clone();
    let window_id = WindowId::new(99).unwrap();
    let id = TabId::new(u64::MAX).unwrap();
    for command in [CreateTab { window_id }, OpenTab { id, window_id }] {
        assert_eq!(state.dispatch(command), Err(BrowserError::WindowNotFound));
        assert_eq!(state, before);
    }
    assert_eq!(
        state.reduce(TabOpened { id, window_id }),
        Err(BrowserError::WindowNotFound)
    );
    assert_eq!(state, before);
    state.dispatch(CreateTab { window_id: first }).unwrap();
    assert_eq!(state.window(first).unwrap().active_tab(), TabId::new(1));
}

#[test]
fn final_id_is_usable_then_automatic_creation_fails_without_wrapping() {
    let (mut state, window_id, other) = setup();
    let previous = TabId::new(u64::MAX - 1).unwrap();
    let last = TabId::new(u64::MAX).unwrap();
    state
        .dispatch(OpenTab {
            id: previous,
            window_id,
        })
        .unwrap();
    state.dispatch(CreateTab { window_id }).unwrap();
    assert_eq!(state.window(window_id).unwrap().active_tab(), Some(last));
    state
        .dispatch(CloseTab {
            window_id,
            tab_id: last,
        })
        .unwrap();
    let before = state.clone();
    assert_eq!(
        state.dispatch(CreateTab { window_id: other }),
        Err(BrowserError::TabIdExhausted)
    );
    assert_eq!(state, before);

    // Explicit IDs remain available for restoring mixed-order metadata.
    let id = TabId::new(1).unwrap();
    state
        .dispatch(OpenTab {
            id,
            window_id: other,
        })
        .unwrap();
    assert_eq!(state.window(other).unwrap().active_tab(), Some(id));
}
