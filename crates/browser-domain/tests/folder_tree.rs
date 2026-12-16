use browser_domain::{
    BrowserCommand::{CreateFolder, CreateProfile, CreateWorkspace, MoveFolder},
    BrowserError::{
        DuplicateFolderId, EmptyName, FolderCycle, FolderNotFound, FolderWorkspaceMismatch,
        WorkspaceNotFound, WorkspaceProfileMismatch,
    },
    BrowserEvent::{FolderCreated, FolderMoved},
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
    }
    for (owner, id) in [(1, 1), (1, 2), (2, 3)] {
        state
            .dispatch(CreateWorkspace {
                profile_id: profile(owner),
                id: space(id),
                name: "Space".into(),
            })
            .unwrap();
    }
    // A -> B -> C and an independent root D. E and F belong to other spaces.
    let mut replay = state.clone();
    for (owner, workspace, n, parent) in [
        (1, 1, 1, None),
        (1, 1, 2, Some(1)),
        (1, 1, 3, Some(2)),
        (1, 1, 4, None),
        (1, 2, 5, None),
        (2, 3, 6, None),
    ] {
        let events = state
            .dispatch(CreateFolder {
                id: folder(n),
                profile_id: profile(owner),
                workspace_id: space(workspace),
                parent: parent.map(folder),
                name: " Notes ".into(),
            })
            .unwrap();
        for event in events {
            replay.reduce(event).unwrap();
        }
        let item = state.folder(folder(n)).unwrap();
        assert_eq!(item.workspace_id(), space(workspace));
        assert_eq!(item.parent(), parent.map(folder));
        assert_eq!(item.name(), "Notes");
    }
    assert_eq!(state, replay);
    state
}

#[test]
fn each_reparenting_preserves_descendants_or_rejects_a_cycle_atomically() {
    let initial = setup();
    let profile_id = profile(1);
    let workspace_id = space(1);
    for n in 1..=4 {
        for target in [None, Some(1), Some(2), Some(3), Some(4)] {
            let mut state = initial.clone();
            let mut replay = initial.clone();
            let id = folder(n);
            let parent = target.map(folder);
            let result = state.dispatch(MoveFolder {
                profile_id,
                workspace_id,
                id,
                parent,
            });
            let event = FolderMoved {
                profile_id,
                workspace_id,
                id,
                parent,
            };
            // Only 1..=3 form a chain; node 4 is independent.
            if target.is_some_and(|p| p == n || (n < p && p <= 3)) {
                assert_eq!(result, Err(FolderCycle));
                assert_eq!(replay.reduce(event), Err(FolderCycle));
                assert_eq!(state, initial);
                assert_eq!(replay, initial);
                continue;
            }
            assert_eq!(result.unwrap(), vec![event.clone()]);
            replay.reduce(event).unwrap();
            assert_eq!(state, replay);
            assert_eq!(state.folder(id).unwrap().parent(), parent);
            for other in (1..=6).map(folder).filter(|&other| other != id) {
                assert_eq!(state.folder(other), initial.folder(other));
            }
        }
    }
}

#[test]
fn invalid_folder_events_never_leave_orphans_or_move_between_spaces() {
    let mut state = setup();
    let before = state.clone();
    let profile_id = profile(1);
    let workspace_id = space(1);
    for (n, parent, name, error) in [
        (1, None, "Duplicate", DuplicateFolderId),
        (7, None, " \t ", EmptyName),
        (7, Some(9), "Missing", FolderNotFound),
        (7, Some(5), "Other workspace", FolderWorkspaceMismatch),
        (7, Some(6), "Other profile", FolderWorkspaceMismatch),
    ] {
        assert_eq!(
            state.reduce(FolderCreated {
                profile_id,
                workspace_id,
                id: folder(n),
                parent: parent.map(folder),
                name: name.into(),
            }),
            Err(error)
        );
        assert_eq!(state, before);
    }
    for (owner, workspace, n, parent, error) in [
        (9, 1, 1, None, browser_domain::BrowserError::ProfileNotFound),
        (1, 9, 1, None, WorkspaceNotFound),
        (2, 1, 1, None, WorkspaceProfileMismatch),
        (1, 1, 8, None, FolderNotFound),
        (1, 1, 5, None, FolderWorkspaceMismatch),
        (1, 1, 1, Some(9), FolderNotFound),
        (1, 1, 1, Some(5), FolderWorkspaceMismatch),
        (1, 1, 1, Some(6), FolderWorkspaceMismatch),
    ] {
        assert_eq!(
            state.dispatch(MoveFolder {
                profile_id: profile(owner),
                workspace_id: space(workspace),
                id: folder(n),
                parent: parent.map(folder),
            }),
            Err(error)
        );
        assert_eq!(state, before);
    }
}

#[test]
fn the_workspace_tree_can_be_read_without_guessing_ids_or_exposing_other_spaces() {
    let state = setup();
    let mut links: Vec<_> = state
        .workspace_folders(space(1))
        .map(|(id, item)| (id, item.parent()))
        .collect();
    links.sort_unstable();
    assert_eq!(
        links,
        [
            (folder(1), None),
            (folder(2), Some(folder(1))),
            (folder(3), Some(folder(2))),
            (folder(4), None)
        ]
    );
    assert_eq!(state.workspace_folders(space(9)).count(), 0);
}
