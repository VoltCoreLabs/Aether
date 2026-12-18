use browser_domain::{
    BrowserCommand::{
        CloseWindow, CreatePrivateProfile, CreateProfile, CreateWindow, CreateWorkspace, OpenTab,
        OpenWindow, ReportWindowFocus,
    },
    BrowserError::{DuplicateProfileId, DuplicateWorkspaceId, PrivateProfile, WindowIdExhausted},
    BrowserEvent::{PrivateProfileCreated, WindowOpened, WorkspaceCreated},
    BrowserState, ProfileId, ProfileMode, TabId, WindowId, WorkspaceId,
};

fn owner(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}
fn space(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}
fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn with_neighbor(id: WindowId) -> BrowserState {
    let mut state = BrowserState::default();
    for command in [
        CreateProfile {
            id: owner(1),
            name: "Regular".into(),
        },
        CreateWorkspace {
            id: space(1),
            profile_id: owner(1),
            name: "Regular workspace".into(),
        },
        OpenWindow {
            id,
            profile_id: owner(1),
            workspace_id: space(1),
        },
        OpenTab {
            id: TabId::new(1).unwrap(),
            window_id: id,
        },
        ReportWindowFocus {
            window_id: id,
            focused: true,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    state
}

#[test]
fn exhausted_window_ids_leave_no_private_profile_workspace_or_reserved_ids() {
    let mut state = with_neighbor(window(u64::MAX));
    let before = state.clone();

    // A sequential control can prepare both objects but fails on the last step.
    let mut sequential = before.clone();
    sequential
        .dispatch(CreatePrivateProfile {
            id: owner(2),
            name: "Private".into(),
        })
        .unwrap();
    sequential
        .dispatch(CreateWorkspace {
            id: space(2),
            profile_id: owner(2),
            name: "Private workspace".into(),
        })
        .unwrap();
    let final_step = CreateWindow {
        profile_id: owner(2),
        workspace_id: space(2),
    };
    assert_eq!(sequential.dispatch(final_step), Err(WindowIdExhausted));
    assert!(sequential.profile(owner(2)).is_some());
    assert!(sequential.workspace(space(2)).is_some());

    for _ in 0..2 {
        assert_eq!(
            state.create_first_private_window(
                owner(2),
                "Private".into(),
                space(2),
                "Private workspace".into()
            ),
            Err(WindowIdExhausted)
        );
        assert_eq!(state, before);
        assert!(state.profile(owner(2)).is_none());
        assert!(state.workspace(space(2)).is_none());
    }
}

#[test]
fn first_private_window_publishes_existing_replay_and_keeps_neighbor_unchanged() {
    let mut state = with_neighbor(window(40));
    let before = state.clone();
    let mut replay = before.clone();
    let neighbor = before.window(window(40)).unwrap();
    let opened = state
        .create_first_private_window(owner(2), " Private ".into(), space(2), " Workspace ".into())
        .unwrap();
    // Existing commands carry the original input; their reducers still
    // normalize the names identically during the live operation and replay.
    assert_eq!(
        opened,
        [
            PrivateProfileCreated {
                id: owner(2),
                name: " Private ".into()
            },
            WorkspaceCreated {
                id: space(2),
                profile_id: owner(2),
                name: " Workspace ".into()
            },
            WindowOpened {
                id: window(41),
                profile_id: owner(2),
                workspace_id: space(2)
            },
        ]
    );
    for event in opened {
        replay.reduce(event).unwrap();
    }
    assert_eq!(replay, state);
    assert_eq!(state.profile(owner(2)).unwrap().name(), "Private");
    assert_eq!(
        state.profile(owner(2)).unwrap().mode(),
        ProfileMode::Private
    );
    assert_eq!(state.workspace(space(2)).unwrap().name(), "Workspace");
    assert_eq!(state.window(window(40)), Some(neighbor));
    assert_eq!(state.focused_window(), Some(window(40)));
    assert!(state.window(window(41)).unwrap().tabs().is_empty());
    assert_eq!(state.profile_layout(owner(2)), Err(PrivateProfile));

    let existing = state.clone();
    assert_eq!(
        state.create_first_private_window(owner(2), "Same".into(), space(3), "Other".into()),
        Err(DuplicateProfileId)
    );
    assert_eq!(state, existing);
    for event in state
        .dispatch(CloseWindow {
            window_id: window(41),
        })
        .unwrap()
    {
        replay.reduce(event).unwrap();
    }
    assert_eq!(replay, state);
    assert!(state.profile(owner(2)).is_none());
    assert!(state.workspace(space(2)).is_none());
    assert_eq!(state.window(window(40)), Some(neighbor));
    assert_eq!(state.focused_window(), Some(window(40)));
}

#[test]
fn a_workspace_conflict_does_not_publish_the_prepared_profile() {
    let mut state = with_neighbor(window(10));
    let before = state.clone();
    assert_eq!(
        state.create_first_private_window(owner(2), "Private".into(), space(1), "Workspace".into()),
        Err(DuplicateWorkspaceId)
    );
    assert_eq!(state, before);
    let result = state
        .create_first_private_window(owner(2), "Private".into(), space(2), "Workspace".into())
        .unwrap();
    assert!(matches!(result.last(), Some(WindowOpened { id, .. }) if *id == window(11)));
}
