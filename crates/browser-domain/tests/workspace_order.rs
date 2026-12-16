use browser_domain::{
    BrowserCommand::{CreateProfile, CreateTab, CreateWorkspace, MoveWorkspace, OpenWindow},
    BrowserError::{ProfileNotFound, WorkspaceNotFound, WorkspaceProfileMismatch},
    BrowserEvent::WorkspaceMoved,
    BrowserState, ProfileId, WindowId, WorkspaceId,
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn space(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}

fn setup() -> BrowserState {
    let mut state = BrowserState::default();
    for profile_id in [profile(1), profile(2)] {
        state
            .dispatch(CreateProfile {
                id: profile_id,
                name: "Profile".into(),
            })
            .unwrap();
        assert!(
            state
                .profile(profile_id)
                .unwrap()
                .workspace_ids()
                .is_empty()
        );
    }
    for (owner, id) in [(1, 7), (2, 1), (1, 3), (1, 5)] {
        state
            .dispatch(CreateWorkspace {
                profile_id: profile(owner),
                id: space(id),
                name: "Space".into(),
            })
            .unwrap();
    }
    state
}

#[test]
fn reordering_is_local_to_a_profile_and_independent_of_active_windows() {
    let mut state = setup();
    let profile_id = profile(1);
    let [a, b, c] = [7, 3, 5].map(space);
    assert_eq!(
        state.profile(profile_id).unwrap().workspace_ids(),
        &[a, b, c]
    );
    let window_id = WindowId::new(1).unwrap();
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id,
            workspace_id: b,
        })
        .unwrap();
    state.dispatch(CreateTab { window_id }).unwrap();
    let window = state.window(window_id).unwrap().clone();
    let mut replay = state.clone();

    for (workspace_id, before, expected) in [
        (c, Some(a), [c, a, b]),
        (c, Some(b), [a, c, b]),
        (a, None, [c, b, a]),
        (b, Some(b), [c, b, a]),
    ] {
        let command = MoveWorkspace {
            profile_id,
            workspace_id,
            before,
        };
        let events = state.dispatch(command.clone()).unwrap();
        assert_eq!(
            events,
            vec![WorkspaceMoved {
                profile_id,
                workspace_id,
                before
            }]
        );
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        assert_eq!(
            state.profile(profile_id).unwrap().workspace_ids(),
            &expected
        );
        assert_eq!(
            state.profile(profile(2)).unwrap().workspace_ids(),
            &[space(1)]
        );
        assert_eq!(state.window(window_id), Some(&window));
        state.dispatch(command).unwrap();
        assert_eq!(state, replay);
    }
}

#[test]
fn unknown_or_foreign_sources_and_anchors_leave_both_orders_intact() {
    let mut state = setup();
    let initial = state.clone();
    for (profile_id, workspace_id, before, error) in [
        (profile(3), space(7), None, ProfileNotFound),
        (profile(1), space(8), None, WorkspaceNotFound),
        (profile(1), space(7), Some(space(8)), WorkspaceNotFound),
        (profile(1), space(1), None, WorkspaceProfileMismatch),
        (
            profile(1),
            space(7),
            Some(space(1)),
            WorkspaceProfileMismatch,
        ),
    ] {
        assert_eq!(
            state.dispatch(MoveWorkspace {
                profile_id,
                workspace_id,
                before
            }),
            Err(error)
        );
        assert_eq!(state, initial);
        assert_eq!(
            state.reduce(WorkspaceMoved {
                profile_id,
                workspace_id,
                before
            }),
            Err(error)
        );
        assert_eq!(state, initial);
    }
}
