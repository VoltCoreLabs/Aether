use browser_domain::{
    BrowserCommand::{
        CloseWindow, CreateFolder, CreatePrivateProfile, CreateProfile, CreateWorkspace, OpenTab,
        OpenWindow, RemoveEmptyFolder, RemoveEmptyWorkspace, SetFolderCollapsed,
    },
    BrowserError::{
        DuplicateFolderId, FolderNotEmpty, FolderNotFound, FolderWorkspaceMismatch,
        WorkspaceNotEmpty, WorkspaceProfileMismatch,
    },
    BrowserEvent::{FolderCreated, FolderRemoved},
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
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

fn create(
    owner: u64,
    workspace: u64,
    id: u64,
    parent: Option<u64>,
) -> browser_domain::BrowserCommand {
    CreateFolder {
        id: folder(id),
        profile_id: profile(owner),
        workspace_id: space(workspace),
        parent: parent.map(folder),
        name: "Folder".into(),
    }
}

fn remove(owner: u64, workspace: u64, id: u64) -> browser_domain::BrowserCommand {
    RemoveEmptyFolder {
        id: folder(id),
        profile_id: profile(owner),
        workspace_id: space(workspace),
    }
}

fn setup() -> BrowserState {
    let mut state = BrowserState::default();
    for (owner, workspaces) in [(1, &[11, 12][..]), (2, &[21][..]), (3, &[31][..])] {
        let id = profile(owner);
        let name = "Profile".into();
        state
            .dispatch(if owner == 3 {
                CreatePrivateProfile { id, name }
            } else {
                CreateProfile { id, name }
            })
            .unwrap();
        for &workspace in workspaces {
            state
                .dispatch(CreateWorkspace {
                    id: space(workspace),
                    profile_id: id,
                    name: "Space".into(),
                })
                .unwrap();
        }
    }
    for (owner, workspace, id, parent) in [
        (1, 11, 25, None),
        (1, 11, 30, None),
        (1, 11, 20, None),
        (1, 11, 5, Some(30)),
        (1, 11, 9, Some(30)),
        (1, 11, 7, Some(30)),
        (1, 12, 12, None),
        (2, 21, 21, None),
        (3, 31, 31, None),
        (3, 31, 32, Some(31)),
    ] {
        state
            .dispatch(create(owner, workspace, id, parent))
            .unwrap();
    }
    state
        .dispatch(SetFolderCollapsed {
            id: folder(30),
            profile_id: profile(1),
            workspace_id: space(11),
            collapsed: true,
        })
        .unwrap();
    state
}

#[test]
fn removing_leaves_replays_and_keeps_sibling_order_parent_and_unrelated_tabs() {
    let mut state = setup();
    let window_id = WindowId::new(70).unwrap();
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id: profile(1),
            workspace_id: space(11),
        })
        .unwrap();
    state
        .dispatch(OpenTab {
            id: TabId::new(71).unwrap(),
            window_id,
        })
        .unwrap();
    let unchanged_window = state.window(window_id).unwrap().clone();
    let mut replay = state.clone();
    for id in [9, 5, 7, 30] {
        let events = state.dispatch(remove(1, 11, id)).unwrap();
        assert_eq!(
            events,
            [FolderRemoved {
                id: folder(id),
                profile_id: profile(1),
                workspace_id: space(11)
            }]
        );
        replay.reduce(events.into_iter().next().unwrap()).unwrap();
        assert_eq!(state, replay);
        assert!(state.folder(folder(id)).is_none());
        assert_eq!(state.window(window_id), Some(&unchanged_window));
        let roots = state.folder_children(space(11), None);
        if id == 30 {
            assert_eq!(roots, [25, 20].map(folder));
        } else {
            assert_eq!(roots, [25, 30, 20].map(folder));
        }
        assert_eq!(state.folder_children(space(21), None), &[folder(21)]);
        if id != 30 {
            assert!(state.folder(folder(30)).unwrap().is_collapsed());
        }
        if id == 9 {
            assert_eq!(
                state.folder_children(space(11), Some(folder(30))),
                &[folder(5), folder(7)]
            );
            assert_eq!(state.folder(folder(7)).unwrap().parent(), Some(folder(30)));
        }
    }
}

#[test]
fn nonleaf_wrong_owner_wrong_workspace_and_unknown_ids_do_not_mutate() {
    let mut state = setup();
    let before = state.clone();
    for (owner, workspace, id, error) in [
        (1, 11, 30, FolderNotEmpty),
        (2, 11, 9, WorkspaceProfileMismatch),
        (1, 12, 9, FolderWorkspaceMismatch),
        (1, 11, 99, FolderNotFound),
    ] {
        assert_eq!(state.dispatch(remove(owner, workspace, id)), Err(error));
        assert_eq!(
            state.reduce(FolderRemoved {
                id: folder(id),
                profile_id: profile(owner),
                workspace_id: space(workspace)
            }),
            Err(error)
        );
        assert_eq!(state, before);
    }
}

#[test]
fn an_empty_workspace_can_be_removed_after_its_final_leaf_but_the_id_stays_retired() {
    let mut state = setup();
    let remove_space = RemoveEmptyWorkspace {
        profile_id: profile(1),
        workspace_id: space(12),
    };
    assert_eq!(state.dispatch(remove_space.clone()), Err(WorkspaceNotEmpty));
    state.dispatch(remove(1, 12, 12)).unwrap();
    state.dispatch(remove_space).unwrap();
    assert!(state.workspace(space(12)).is_none());
    let before = state.clone();
    assert_eq!(
        state.dispatch(create(2, 21, 12, None)),
        Err(DuplicateFolderId)
    );
    assert_eq!(
        state.reduce(FolderCreated {
            id: folder(12),
            profile_id: profile(1),
            workspace_id: space(11),
            parent: None,
            name: "Folder".into()
        }),
        Err(DuplicateFolderId)
    );
    assert_eq!(state, before);
    state.dispatch(create(2, 21, 61, None)).unwrap();
    assert_eq!(
        state.folder_children(space(21), None),
        &[folder(21), folder(61)]
    );
}

#[test]
fn private_final_window_cleanup_retires_only_the_removed_folder_ids() {
    let mut state = setup();
    let window_id = WindowId::new(61).unwrap();
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id: profile(3),
            workspace_id: space(31),
        })
        .unwrap();
    let mut replay = state.clone();
    for event in state.dispatch(CloseWindow { window_id }).unwrap() {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
    let before = state.clone();
    for id in [31, 32] {
        assert!(state.folder(folder(id)).is_none());
        assert_eq!(
            state.dispatch(create(1, 11, id, None)),
            Err(DuplicateFolderId)
        );
        assert_eq!(state, before);
    }
    assert_eq!(state.folder_children(space(21), None), &[folder(21)]);
}
