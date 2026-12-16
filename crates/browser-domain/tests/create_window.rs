use browser_domain::{
    BrowserCommand::{
        self, CloseWindow, CreateProfile, CreateWindow, CreateWorkspace, OpenWindow,
        ReportWindowFocus,
    },
    BrowserError::{ProfileNotFound, WindowIdExhausted, WindowNotFound, WorkspaceProfileMismatch},
    BrowserEvent::{WindowClosed, WindowFocusReported, WindowOpened},
    BrowserState, ProfileId, WindowId, WorkspaceId,
    session::WindowLayout,
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn space(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}

fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn setup() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: profile(n),
                name: "Profile".into(),
            })
            .unwrap();
        state
            .dispatch(CreateWorkspace {
                id: space(n),
                profile_id: profile(n),
                name: "Space".into(),
            })
            .unwrap();
    }
    state
}

fn create(owner: u64) -> BrowserCommand {
    CreateWindow {
        profile_id: profile(owner),
        workspace_id: space(owner),
    }
}

fn expect_next(state: &mut BrowserState, owner: u64, next: u64) {
    assert_eq!(
        state.dispatch(create(owner)).unwrap(),
        vec![WindowOpened {
            id: window(next),
            profile_id: profile(owner),
            workspace_id: space(owner)
        }]
    );
}

#[test]
fn generated_ids_span_profiles_and_replay_through_manual_opens_and_closes() {
    let mut state = setup();
    let mut replay = state.clone();
    for command in [
        create(1),
        ReportWindowFocus {
            window_id: window(1),
            focused: true,
        },
        create(2),
        CloseWindow {
            window_id: window(2),
        },
        OpenWindow {
            id: window(70),
            profile_id: profile(2),
            workspace_id: space(2),
        },
        CloseWindow {
            window_id: window(70),
        },
        OpenWindow {
            id: window(9),
            profile_id: profile(1),
            workspace_id: space(1),
        },
    ] {
        for event in state.dispatch(command).unwrap() {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
    }
    for model in [&mut state, &mut replay] {
        expect_next(model, 2, 71);
        expect_next(model, 1, 72);
        assert_eq!(model.focused_window(), Some(window(1)));
    }
    for event in [
        WindowClosed {
            window_id: window(70),
        },
        WindowFocusReported {
            window_id: window(2),
            focused: true,
        },
    ] {
        assert_eq!(state.reduce(event), Err(WindowNotFound));
        assert_eq!(state, replay);
    }
}

#[test]
fn rejected_commands_and_events_do_not_consume_a_window_id() {
    let mut state = setup();
    let before = state.clone();
    assert_eq!(state.dispatch(create(3)), Err(ProfileNotFound));
    assert_eq!(
        state.dispatch(CreateWindow {
            profile_id: profile(1),
            workspace_id: space(2)
        }),
        Err(WorkspaceProfileMismatch)
    );
    assert_eq!(
        state.reduce(WindowOpened {
            id: window(u64::MAX),
            profile_id: profile(2),
            workspace_id: space(1)
        }),
        Err(WorkspaceProfileMismatch)
    );
    assert_eq!(state, before);
    expect_next(&mut state, 2, 1);
}

#[test]
fn only_successful_layout_restoration_advances_the_window_allocator() {
    let mut state = setup();
    let initial = state.clone();
    let layout = |id, owner| WindowLayout {
        id: window(id),
        workspace_id: space(owner),
        tabs: vec![],
        active_tab: None,
        tab_recency: vec![],
        recently_closed: vec![],
    };
    assert!(
        state
            .restore_profile_layout(profile(1), &[layout(u64::MAX, 1), layout(5, 2)])
            .is_err()
    );
    assert_eq!(state, initial);
    state
        .restore_profile_layout(profile(1), &[layout(40, 1), layout(8, 1)])
        .unwrap();
    expect_next(&mut state, 2, 41);
}

#[test]
fn maximum_window_id_does_not_wrap_or_reopen_after_close() {
    let mut state = setup();
    state
        .dispatch(OpenWindow {
            id: window(u64::MAX - 1),
            profile_id: profile(1),
            workspace_id: space(1),
        })
        .unwrap();
    expect_next(&mut state, 2, u64::MAX);
    state
        .dispatch(CloseWindow {
            window_id: window(u64::MAX),
        })
        .unwrap();
    let before = state.clone();
    assert_eq!(state.dispatch(create(1)), Err(WindowIdExhausted));
    assert_eq!(state, before);
    // Explicit, previously unused IDs remain valid even after exhaustion.
    state
        .dispatch(OpenWindow {
            id: window(1),
            profile_id: profile(2),
            workspace_id: space(2),
        })
        .unwrap();
    assert_eq!(state.dispatch(create(2)), Err(WindowIdExhausted));
}
