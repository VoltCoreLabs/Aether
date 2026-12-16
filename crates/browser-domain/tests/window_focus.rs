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
