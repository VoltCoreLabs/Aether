use browser_domain::{
    BrowserCommand::{
        CreateFolder, CreatePrivateProfile, CreateProfile, CreateWorkspace, MoveWorkspace,
        OpenWindow, RemoveEmptyWorkspace, ReportWindowFocus,
    },
    BrowserError::{
        DuplicateWorkspaceId, PrivateProfile, ProfileNotFound, WorkspaceNotEmpty,
        WorkspaceNotFound, WorkspaceProfileMismatch,
    },
    BrowserEvent::{EmptyWorkspaceRemoved, WorkspaceCreated},
    BrowserState, FolderId, ProfileId, WindowId, WorkspaceId,
    session::RestoreLayoutError,
};

fn profile(value: u64) -> ProfileId {
    ProfileId::new(value).unwrap()
}

fn space(value: u64) -> WorkspaceId {
    WorkspaceId::new(value).unwrap()
}

fn setup() -> BrowserState {
    let mut state = BrowserState::default();
    for (owner, spaces) in [(1, &[11, 12, 13][..]), (2, &[21][..]), (3, &[31][..])] {
        let id = profile(owner);
        let name = "Same".into();
        let create = if owner == 3 {
            CreatePrivateProfile { id, name }
        } else {
            CreateProfile { id, name }
        };
        state.dispatch(create).unwrap();
        for &n in spaces {
            state
                .dispatch(CreateWorkspace {
                    id: space(n),
                    profile_id: id,
                    name: "Space".into(),
                })
                .unwrap();
        }
    }
    state
}

fn remove(owner: u64, n: u64) -> browser_domain::BrowserCommand {
    RemoveEmptyWorkspace {
        profile_id: profile(owner),
        workspace_id: space(n),
    }
}

#[test]
fn removal_is_replayable_and_keeps_other_workspaces_in_their_existing_order() {
    let mut state = setup();
    state
        .dispatch(MoveWorkspace {
            profile_id: profile(1),
            workspace_id: space(13),
            before: Some(space(11)),
        })
        .unwrap();
    let mut replay = state.clone();
    let outside = state.profile(profile(2)).unwrap().clone();
    let events = state.dispatch(remove(1, 11)).unwrap();
    assert_eq!(
        events,
        vec![EmptyWorkspaceRemoved {
            profile_id: profile(1),
            workspace_id: space(11)
        }]
    );
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
    assert_eq!(
        state.profile(profile(1)).unwrap().workspace_ids(),
        &[space(13), space(12)]
    );
    assert_eq!(state.profile(profile(2)), Some(&outside));
    assert!(state.workspace(space(11)).is_none());

    state.dispatch(remove(2, 21)).unwrap();
    assert!(
        state
            .profile(profile(2))
            .unwrap()
            .workspace_ids()
            .is_empty()
    );
}

#[test]
fn live_windows_folders_and_wrong_owners_block_removal_without_mutation() {
    let mut state = setup();
    let window_id = WindowId::new(1).unwrap();
    let folder_id = FolderId::new(1).unwrap();
    for command in [
        OpenWindow {
            id: window_id,
            profile_id: profile(1),
            workspace_id: space(11),
        },
        ReportWindowFocus {
            window_id,
            focused: true,
        },
        CreateFolder {
            id: folder_id,
            profile_id: profile(1),
            workspace_id: space(12),
            parent: None,
            name: "Contents".into(),
        },
    ] {
        state.dispatch(command).unwrap();
    }
    assert!(state.window(window_id).unwrap().tabs().is_empty());
    let before = state.clone();
    for (owner, id, error) in [
        (1, 11, WorkspaceNotEmpty),
        (1, 12, WorkspaceNotEmpty),
        (2, 13, WorkspaceProfileMismatch),
        (1, 91, WorkspaceNotFound),
        (9, 13, ProfileNotFound),
        (3, 31, PrivateProfile),
    ] {
        assert_eq!(state.dispatch(remove(owner, id)), Err(error));
        assert_eq!(state, before);
        assert_eq!(
            state.reduce(EmptyWorkspaceRemoved {
                profile_id: profile(owner),
                workspace_id: space(id)
            }),
            Err(error)
        );
        assert_eq!(state, before);
    }
    assert_eq!(state.focused_window(), Some(window_id));
    assert!(state.folder(folder_id).is_some());
}

#[test]
fn a_removed_id_cannot_be_reused_or_restored_from_an_older_snapshot() {
    let mut state = setup();
    let old = state.profile_layout(profile(1)).unwrap();
    state.dispatch(remove(1, 12)).unwrap();
    let before = state.clone();
    assert_eq!(state.dispatch(remove(1, 12)), Err(WorkspaceNotFound));
    assert_eq!(state, before);
    for owner in [profile(1), profile(2)] {
        assert_eq!(
            state.dispatch(CreateWorkspace {
                profile_id: owner,
                id: space(12),
                name: "New".into()
            }),
            Err(DuplicateWorkspaceId)
        );
        assert_eq!(
            state.reduce(WorkspaceCreated {
                profile_id: owner,
                id: space(12),
                name: "New".into()
            }),
            Err(DuplicateWorkspaceId)
        );
        assert_eq!(state, before);
    }
    assert_eq!(
        state.restore_profile_snapshot(profile(1), &old),
        Err(RestoreLayoutError::WorkspaceSetMismatch(profile(1)))
    );
    assert_eq!(state, before);
}
