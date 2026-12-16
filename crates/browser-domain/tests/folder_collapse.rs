use browser_domain::{
    BrowserCommand::{
        CreateFolder, CreateProfile, CreateWorkspace, MoveFolder, SetFolderCollapsed,
    },
    BrowserError::{
        FolderNotFound, FolderWorkspaceMismatch, ProfileNotFound, WorkspaceNotFound,
        WorkspaceProfileMismatch,
    },
    BrowserEvent::FolderCollapseSet,
    BrowserState, FolderId, ProfileId, WorkspaceId,
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn space(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}

fn folder(n: u64) -> FolderId {
    FolderId::new(n).unwrap()
}

fn setup() -> BrowserState {
    let mut state = BrowserState::default();
    for owner in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: profile(owner),
                name: "Profile".into(),
            })
            .unwrap();
        state
            .dispatch(CreateWorkspace {
                id: space(owner),
                profile_id: profile(owner),
                name: "Workspace".into(),
            })
            .unwrap();
    }
    for (owner, id, parent) in [
        (1, 1, None),
        (1, 2, Some(1)),
        (1, 3, Some(2)),
        (1, 4, None),
        (2, 5, None),
    ] {
        state
            .dispatch(CreateFolder {
                profile_id: profile(owner),
                workspace_id: space(owner),
                id: folder(id),
                parent: parent.map(folder),
                name: "Notes".into(),
            })
            .unwrap();
    }
    state
}

fn visible(state: &BrowserState, n: u64) -> bool {
    state
        .is_folder_visible(profile(1), space(1), folder(n))
        .unwrap()
}

fn set(state: &mut BrowserState, n: u64, collapsed: bool) {
    let profile_id = profile(1);
    let workspace_id = space(1);
    let id = folder(n);
    let mut replay = state.clone();
    let events = state
        .dispatch(SetFolderCollapsed {
            id,
            profile_id,
            workspace_id,
            collapsed,
        })
        .unwrap();
    assert_eq!(
        events,
        vec![FolderCollapseSet {
            id,
            profile_id,
            workspace_id,
            collapsed
        }]
    );
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(replay, *state);
}

#[test]
fn expanding_an_ancestor_does_not_clear_a_nested_collapse() {
    let mut state = setup();
    let initial = state.clone();
    assert!((1..=4).all(|n| visible(&state, n)));
    set(&mut state, 2, true);
    assert!(visible(&state, 2));
    assert!(!visible(&state, 3));
    set(&mut state, 1, true);
    let once = state.clone();
    set(&mut state, 1, true);
    assert_eq!(state, once);
    assert!(visible(&state, 1));
    assert!(!visible(&state, 2));
    assert!(!visible(&state, 3));
    assert!(visible(&state, 4));
    assert!(
        state
            .is_folder_visible(profile(2), space(2), folder(5))
            .unwrap()
    );

    set(&mut state, 1, false);
    assert!(visible(&state, 2));
    assert!(state.folder(folder(2)).unwrap().is_collapsed());
    assert!(!visible(&state, 3));
    set(&mut state, 2, false);
    assert_eq!(state, initial);
}

#[test]
fn moving_a_subtree_under_an_empty_collapsed_folder_updates_visibility_immediately() {
    let mut state = setup();
    set(&mut state, 4, true);
    for parent in [Some(4), None, Some(1)] {
        state
            .dispatch(MoveFolder {
                profile_id: profile(1),
                workspace_id: space(1),
                id: folder(2),
                parent: parent.map(folder),
            })
            .unwrap();
        assert!(visible(&state, 4));
        assert_eq!(visible(&state, 2), parent != Some(4));
        assert_eq!(visible(&state, 3), parent != Some(4));
        assert!(!state.folder(folder(2)).unwrap().is_collapsed());
        assert_eq!(state.folder(folder(3)).unwrap().parent(), Some(folder(2)));
    }
}

#[test]
fn invalid_scopes_cannot_read_or_change_a_folders_collapse_state() {
    let mut state = setup();
    let initial = state.clone();
    for (owner, workspace, id, error) in [
        (9, 1, 2, ProfileNotFound),
        (1, 9, 2, WorkspaceNotFound),
        (2, 1, 2, WorkspaceProfileMismatch),
        (1, 1, 5, FolderWorkspaceMismatch),
        (1, 1, 9, FolderNotFound),
    ] {
        let profile_id = profile(owner);
        let workspace_id = space(workspace);
        let id = folder(id);
        assert_eq!(
            state.is_folder_visible(profile_id, workspace_id, id),
            Err(error)
        );
        assert_eq!(
            state.dispatch(SetFolderCollapsed {
                id,
                profile_id,
                workspace_id,
                collapsed: true
            }),
            Err(error)
        );
        assert_eq!(state, initial);
        assert_eq!(
            state.reduce(FolderCollapseSet {
                id,
                profile_id,
                workspace_id,
                collapsed: true
            }),
            Err(error)
        );
        assert_eq!(state, initial);
    }
}
