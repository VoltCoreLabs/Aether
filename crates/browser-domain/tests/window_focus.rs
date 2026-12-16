use browser_domain::{
    BrowserCommand, BrowserError, BrowserEvent, BrowserState, ProfileId, TabId, WindowId,
    WorkspaceId,
};

fn open_profile_window(state: &mut BrowserState, id: u64) -> WindowId {
    let profile_id = ProfileId::new(id).unwrap();
    let workspace_id = WorkspaceId::new(id).unwrap();
    let window_id = WindowId::new(id).unwrap();
    for command in [
        BrowserCommand::CreateProfile {
            id: profile_id,
            name: format!("Profile {id}"),
        },
        BrowserCommand::CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Default".into(),
        },
        BrowserCommand::OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    window_id
}

#[test]
fn focus_reports_replay_without_late_blur_clearing_another_window() {
    let mut state = BrowserState::default();
    let first = open_profile_window(&mut state, 1);
    let second = open_profile_window(&mut state, 2);
    assert_eq!(state.focused_window(), None);
    let mut replay = state.clone();
    for (window_id, focused, expected) in [
        (first, true, Some(first)),
        (second, true, Some(second)),
        (first, false, Some(second)),
        (second, true, Some(second)),
        (second, false, None),
        (second, false, None),
    ] {
        let events = state
            .dispatch(BrowserCommand::ReportWindowFocus { window_id, focused })
            .unwrap();
        assert_eq!(
            events,
            vec![BrowserEvent::WindowFocusReported { window_id, focused }]
        );
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state.focused_window(), expected);
        assert_eq!(replay, state);
    }
}

#[test]
fn window_focus_and_per_window_tab_selection_are_independent() {
    let mut state = BrowserState::default();
    let first = open_profile_window(&mut state, 1);
    state
        .dispatch(BrowserCommand::ReportWindowFocus {
            window_id: first,
            focused: true,
        })
        .unwrap();

    let window_id = open_profile_window(&mut state, 2);
    let [a, b, c] = [1, 2, 3].map(|id| TabId::new(id).unwrap());
    for id in [a, b, c] {
        state
            .dispatch(BrowserCommand::OpenTab { id, window_id })
            .unwrap();
    }
    state
        .dispatch(BrowserCommand::ActivateTab {
            window_id,
            tab_id: a,
        })
        .unwrap();
    assert_eq!(state.focused_window(), Some(first));
    let before = state.window(window_id).unwrap().clone();
    state
        .dispatch(BrowserCommand::ReportWindowFocus {
            window_id,
            focused: true,
        })
        .unwrap();
    assert_eq!(state.window(window_id), Some(&before));

    state
        .dispatch(BrowserCommand::CloseTab {
            window_id,
            tab_id: a,
        })
        .unwrap();
    assert_eq!(state.window(window_id).unwrap().active_tab(), Some(c));
    assert_eq!(state.focused_window(), Some(window_id));
}

#[test]
fn unknown_window_focus_reports_fail_atomically_on_dispatch_and_replay() {
    let mut state = BrowserState::default();
    let known = open_profile_window(&mut state, 1);
    state
        .dispatch(BrowserCommand::ReportWindowFocus {
            window_id: known,
            focused: true,
        })
        .unwrap();
    let before = state.clone();
    let window_id = WindowId::new(2).unwrap();
    for focused in [true, false] {
        assert_eq!(
            state.dispatch(BrowserCommand::ReportWindowFocus { window_id, focused }),
            Err(BrowserError::WindowNotFound)
        );
        assert_eq!(state, before);
        assert_eq!(
            state.reduce(BrowserEvent::WindowFocusReported { window_id, focused }),
            Err(BrowserError::WindowNotFound)
        );
        assert_eq!(state, before);
    }
}

#[test]
fn closing_a_window_replays_without_losing_another_profiles_tabs_or_focus() {
    use BrowserCommand::{CloseTab, CloseWindow, CreateTab, OpenTab, ReportWindowFocus};

    let mut state = BrowserState::default();
    let first = open_profile_window(&mut state, 1);
    let second = open_profile_window(&mut state, 2);
    let [a, b, retained, other] = [8, 12, 9, 2].map(|n| TabId::new(n).unwrap());
    for (window_id, id) in [(first, a), (first, b), (first, retained), (second, other)] {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: retained,
        })
        .unwrap();
    state
        .dispatch(ReportWindowFocus {
            window_id: second,
            focused: true,
        })
        .unwrap();
    let mut replay = state.clone();
    let profile = state.window(first).unwrap().profile_id();
    let workspace = state.window(first).unwrap().workspace_id();
    let untouched = state.window(second).unwrap().clone();

    let events = state.dispatch(CloseWindow { window_id: first }).unwrap();
    assert_eq!(
        events,
        vec![BrowserEvent::WindowClosed { window_id: first }]
    );
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
    assert_eq!(state.focused_window(), Some(second));
    assert!(state.window(first).is_none());
    assert!(state.profile_layout(profile).unwrap().windows().is_empty());
    assert!(state.workspace(workspace).is_some());
    for id in [a, b, retained] {
        assert!(state.tab(id).is_none());
    }
    assert_eq!(state.window(second), Some(&untouched));
    assert_eq!(state.tab(other).unwrap().window_id(), second);
    state.dispatch(CreateTab { window_id: second }).unwrap();
    assert_eq!(state.window(second).unwrap().active_tab(), TabId::new(13));
}

#[test]
fn closing_the_focused_window_clears_focus_and_rejects_late_reports() {
    use BrowserCommand::{CloseWindow, ReportWindowFocus};

    let mut state = BrowserState::default();
    let window_id = open_profile_window(&mut state, 1);
    let other = open_profile_window(&mut state, 2);
    state
        .dispatch(ReportWindowFocus {
            window_id,
            focused: true,
        })
        .unwrap();
    state.dispatch(CloseWindow { window_id }).unwrap();
    assert_eq!(state.focused_window(), None);
    assert!(state.window(other).is_some());

    let before = state.clone();
    for command in [
        CloseWindow { window_id },
        ReportWindowFocus {
            window_id,
            focused: true,
        },
    ] {
        assert_eq!(state.dispatch(command), Err(BrowserError::WindowNotFound));
        assert_eq!(state, before);
    }
    assert_eq!(
        state.reduce(BrowserEvent::WindowClosed { window_id }),
        Err(BrowserError::WindowNotFound)
    );
    assert_eq!(state, before);
    state.dispatch(CloseWindow { window_id: other }).unwrap();
    assert!(state.window(other).is_none());
}

#[test]
fn closed_ids_stay_retired_across_profiles_replay_and_layout_restore() {
    use BrowserCommand::{CloseWindow, OpenWindow, ReportWindowFocus};
    use browser_domain::session::RestoreLayoutError;

    let mut state = BrowserState::default();
    let window_id = open_profile_window(&mut state, 9);
    let first = state.window(window_id).unwrap().profile_id();
    let saved = state.profile_layout(first).unwrap();
    let other = open_profile_window(&mut state, 7);
    let profile_id = state.window(other).unwrap().profile_id();
    let workspace_id = state.window(other).unwrap().workspace_id();
    state
        .dispatch(BrowserCommand::CreateTab { window_id: other })
        .unwrap();
    state
        .dispatch(ReportWindowFocus {
            window_id: other,
            focused: true,
        })
        .unwrap();
    let mut replay = state.clone();
    for event in state.dispatch(CloseWindow { window_id }).unwrap() {
        replay.reduce(event).unwrap();
    }
    let before = state.clone();
    assert_eq!(
        state.dispatch(OpenWindow {
            id: window_id,
            profile_id,
            workspace_id
        }),
        Err(BrowserError::DuplicateWindowId)
    );
    assert_eq!(
        replay.reduce(BrowserEvent::WindowOpened {
            id: window_id,
            profile_id,
            workspace_id
        }),
        Err(BrowserError::DuplicateWindowId)
    );
    assert_eq!(
        state.restore_profile_layout(first, saved.windows()),
        Err(RestoreLayoutError::Domain(BrowserError::DuplicateWindowId))
    );
    for event in [
        BrowserEvent::WindowFocusReported {
            window_id,
            focused: true,
        },
        BrowserEvent::WindowFocusReported {
            window_id,
            focused: false,
        },
        BrowserEvent::WindowClosed { window_id },
    ] {
        assert_eq!(replay.reduce(event), Err(BrowserError::WindowNotFound));
        assert_eq!(replay, before);
    }
    assert_eq!(state, before);
    assert_eq!(state.focused_window(), Some(other));

    // An unused ID below both previously opened IDs is still valid.
    state
        .dispatch(OpenWindow {
            id: WindowId::new(1).unwrap(),
            profile_id,
            workspace_id,
        })
        .unwrap();
}
