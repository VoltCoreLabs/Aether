use browser_domain::{
    BrowserCommand::{CreateFolder, CreateProfile, CreateWorkspace, MoveFolder, ReorderFolder},
    BrowserError::{
        FolderNotFound, FolderParentMismatch, FolderWorkspaceMismatch, WorkspaceProfileMismatch,
    },
    BrowserEvent::FolderReordered,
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
                profile_id: profile(owner),
                id: space(owner),
                name: "Space".into(),
            })
            .unwrap();
    }
    for (owner, id, parent) in [
        (1, 7, None),
        (1, 4, None),
        (1, 6, None),
        (1, 8, Some(7)),
        (1, 2, Some(7)),
        (1, 1, Some(7)),
        (1, 5, Some(4)),
        (1, 3, Some(2)),
        (2, 9, None),
    ] {
        state
            .dispatch(CreateFolder {
                profile_id: profile(owner),
                workspace_id: space(owner),
                id: folder(id),
                parent: parent.map(folder),
                name: "Folder".into(),
            })
            .unwrap();
    }
    state
}

fn children(state: &BrowserState, parent: Option<u64>) -> &[FolderId] {
    state.folder_children(space(1), parent.map(folder))
}

#[test]
fn sibling_positions_follow_creation_and_replay_all_moves_against_a_list() {
    let mut state = setup();
    let mut replay = state.clone();
    for (parent, ids) in [(None, [7, 4, 6]), (Some(7), [8, 2, 1])] {
        let mut order = ids.map(folder).to_vec();
        assert_eq!(children(&state, parent), order);
        for id in ids.map(folder) {
            for before in ids.map(folder).map(Some).into_iter().chain([None]) {
                let profile_id = profile(1);
                let workspace_id = space(1);
                let expected_parent = parent.map(folder);
                let event = FolderReordered {
                    profile_id,
                    workspace_id,
                    id,
                    parent: expected_parent,
                    before,
                };
                assert_eq!(
                    state
                        .dispatch(ReorderFolder {
                            profile_id,
                            workspace_id,
                            id,
                            parent: expected_parent,
                            before
                        })
                        .unwrap(),
                    vec![event.clone()]
                );
                replay.reduce(event).unwrap();
                if before != Some(id) {
                    order.retain(|&item| item != id);
                    let at = order
                        .iter()
                        .position(|&item| Some(item) == before)
                        .unwrap_or(order.len());
                    order.insert(at, id);
                }
                assert_eq!(children(&state, parent), order);
                assert_eq!(state, replay);
                assert_eq!(children(&state, Some(2)), &[folder(3)]);
                assert_eq!(state.folder_children(space(2), None), &[folder(9)]);
            }
        }
    }
}

#[test]
fn changing_parent_appends_the_subtree_once_and_preserves_its_children() {
    let mut state = setup();
    let mut replay = state.clone();
    for (step, parent) in [Some(7), Some(4), Some(4), None, Some(7)]
        .into_iter()
        .enumerate()
    {
        for event in state
            .dispatch(MoveFolder {
                profile_id: profile(1),
                workspace_id: space(1),
                id: folder(2),
                parent: parent.map(folder),
            })
            .unwrap()
        {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        assert_eq!(
            state.folder(folder(2)).unwrap().parent(),
            parent.map(folder)
        );
        assert_eq!(children(&state, Some(2)), &[folder(3)]);
        for root in [None, Some(7), Some(4)] {
            let count = children(&state, root)
                .iter()
                .filter(|&&id| id == folder(2))
                .count();
            assert_eq!(count, usize::from(root == parent));
        }
        if step == 0 {
            assert_eq!(
                children(&state, Some(7)),
                &[folder(8), folder(2), folder(1)]
            );
        } else if parent == Some(4) {
            assert_eq!(children(&state, Some(4)), &[folder(5), folder(2)]);
        } else if parent.is_none() {
            assert_eq!(
                children(&state, None),
                &[folder(7), folder(4), folder(6), folder(2)]
            );
        }
    }
    assert_eq!(
        children(&state, Some(7)),
        &[folder(8), folder(1), folder(2)]
    );
    assert!(state.folder_children(space(2), Some(folder(7))).is_empty());
}

#[test]
fn reordering_requires_the_same_owner_workspace_and_parent_on_both_paths() {
    let mut state = setup();
    let initial = state.clone();
    for (owner, id, anchor, error) in [
        (2, 8, 2, WorkspaceProfileMismatch),
        (1, 8, 9, FolderWorkspaceMismatch),
        (1, 9, 8, FolderWorkspaceMismatch),
        (1, 8, 5, FolderParentMismatch),
        (1, 8, 7, FolderParentMismatch),
        (1, 7, 0, FolderParentMismatch),
        (1, 8, 40, FolderNotFound),
        (1, 40, 8, FolderNotFound),
    ] {
        let profile_id = profile(owner);
        let workspace_id = space(1);
        let id = folder(id);
        let parent = Some(folder(7));
        let before = (anchor != 0).then(|| folder(anchor));
        assert_eq!(
            state.dispatch(ReorderFolder {
                profile_id,
                workspace_id,
                id,
                parent,
                before
            }),
            Err(error)
        );
        assert_eq!(state, initial);
        assert_eq!(
            state.reduce(FolderReordered {
                profile_id,
                workspace_id,
                id,
                parent,
                before
            }),
            Err(error)
        );
        assert_eq!(state, initial);
    }
}
