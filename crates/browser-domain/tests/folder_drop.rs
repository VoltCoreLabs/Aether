use browser_domain::{
    BrowserCommand::{
        self, CloseTab, CreateFolder, CreateProfile, CreateWorkspace, MoveFolder, MoveFolderBefore,
        OpenTab, OpenWindow, SetFolderCollapsed, SetTabFolder,
    },
    BrowserError::{
        FolderCycle, FolderNotFound, FolderParentMismatch, FolderWorkspaceMismatch,
        WorkspaceProfileMismatch,
    },
    BrowserEvent::FolderMovedBefore,
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}
fn workspace(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}
fn folder(n: u64) -> FolderId {
    FolderId::new(n).unwrap()
}
fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}
fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn fixture() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: profile(n),
                name: "Profile".into(),
            })
            .unwrap();
    }
    for (s, p) in [(1, 1), (2, 1), (3, 2)] {
        state
            .dispatch(CreateWorkspace {
                id: workspace(s),
                profile_id: profile(p),
                name: "Workspace".into(),
            })
            .unwrap();
    }
    for (id, s, p, parent) in [
        (1, 1, 1, None),
        (2, 1, 1, None),
        (11, 1, 1, None),
        (3, 1, 1, Some(1)),
        (7, 1, 1, Some(1)),
        (4, 1, 1, Some(3)),
        (8, 1, 1, Some(4)),
        (9, 1, 1, Some(8)),
        (6, 1, 1, Some(2)),
        (5, 1, 1, Some(2)),
        (10, 1, 1, Some(2)),
        (12, 2, 1, None),
        (13, 3, 2, None),
    ] {
        state
            .dispatch(CreateFolder {
                id: folder(id),
                profile_id: profile(p),
                workspace_id: workspace(s),
                parent: parent.map(folder),
                name: format!("Folder {id}"),
            })
            .unwrap();
    }
    state
        .dispatch(SetFolderCollapsed {
            id: folder(4),
            profile_id: profile(1),
            workspace_id: workspace(1),
            collapsed: true,
        })
        .unwrap();
    state
        .dispatch(OpenWindow {
            id: window(1),
            profile_id: profile(1),
            workspace_id: workspace(1),
        })
        .unwrap();
    for n in [1, 2] {
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id: window(1),
            })
            .unwrap();
        state
            .dispatch(SetTabFolder {
                window_id: window(1),
                tab_id: tab(n),
                folder_id: Some(folder(4)),
            })
            .unwrap();
    }
    state
        .dispatch(CloseTab {
            window_id: window(1),
            tab_id: tab(2),
        })
        .unwrap();
    state
}

fn drag(
    source: u64,
    expected_parent: Option<u64>,
    parent: Option<u64>,
    before: u64,
) -> BrowserCommand {
    MoveFolderBefore {
        id: folder(source),
        profile_id: profile(1),
        workspace_id: workspace(1),
        expected_parent: expected_parent.map(folder),
        parent: parent.map(folder),
        before: folder(before),
    }
}

fn children(state: &BrowserState, parent: Option<u64>) -> &[FolderId] {
    state.folder_children(workspace(1), parent.map(folder))
}

#[test]
fn anchored_drop_replays_once_and_preserves_a_subtree_and_retained_tab_placement() {
    let mut state = fixture();
    let mut replay = fixture();
    let initial = state.clone();
    let events = state.dispatch(drag(3, Some(1), Some(2), 5)).unwrap();
    assert_eq!(
        events,
        [FolderMovedBefore {
            id: folder(3),
            profile_id: profile(1),
            workspace_id: workspace(1),
            expected_parent: Some(folder(1)),
            parent: Some(folder(2)),
            before: folder(5)
        }]
    );
    replay.reduce(events[0].clone()).unwrap();
    assert_eq!(state, replay);
    assert_eq!(children(&state, Some(1)), [folder(7)]);
    assert_eq!(
        children(&state, Some(2)),
        [folder(6), folder(3), folder(5), folder(10)]
    );
    assert_eq!(state.folder(folder(3)).unwrap().parent(), Some(folder(2)));
    for id in [4, 8, 9, 12, 13].map(folder) {
        assert_eq!(state.folder(id), initial.folder(id));
    }
    assert_eq!(children(&state, Some(3)), [folder(4)]);
    assert_eq!(state.window(window(1)), initial.window(window(1)));
    let live = state.window(window(1)).unwrap();
    assert_eq!(live.tab_folder(tab(1)), Some(folder(4)));
    assert_eq!(live.tab_folder(tab(2)), Some(folder(4)));
    assert_eq!(live.recently_closed(), [tab(2)]);
    let before_repeat = state.clone();
    assert_eq!(state.reduce(events[0].clone()), Err(FolderParentMismatch));
    assert_eq!(state, before_repeat);
}

#[test]
fn moving_before_a_root_sibling_cleans_up_the_empty_source_group() {
    let mut state = fixture();
    // Folder 9 is the sole child of 8, and the destination is the root group.
    state.dispatch(drag(9, Some(8), None, 11)).unwrap();
    assert_eq!(children(&state, Some(8)), []);
    assert_eq!(
        children(&state, None),
        [folder(1), folder(2), folder(9), folder(11)]
    );
    assert_eq!(state.folder(folder(9)).unwrap().parent(), None);
}

#[test]
fn stale_scopes_anchors_and_descendant_targets_are_rejected_before_either_group_changes() {
    let mut state = fixture();
    let initial = state.clone();
    let cases = [
        ((1, 1, 3, Some(2), Some(2), 5), FolderParentMismatch), // source parent is stale
        ((1, 1, 3, Some(1), Some(1), 7), FolderParentMismatch), // route same-parent via ReorderFolder
        ((1, 1, 3, Some(1), Some(2), 3), FolderParentMismatch), // source is not a drop anchor
        ((1, 1, 3, Some(1), Some(2), 7), FolderParentMismatch), // stale anchor's group
        ((1, 1, 3, Some(1), Some(8), 9), FolderCycle),          // valid anchor, invalid parent
        ((1, 1, 3, Some(1), Some(2), 12), FolderWorkspaceMismatch), // same profile, other workspace
        ((1, 1, 3, Some(1), Some(2), 13), FolderWorkspaceMismatch), // other profile
        ((2, 1, 3, Some(1), Some(2), 5), WorkspaceProfileMismatch),
        ((1, 1, 3, Some(1), Some(2), 99), FolderNotFound),
    ];
    for ((p, s, from, expected, to, before), error) in cases {
        let (id, profile_id, workspace_id, expected_parent, parent, before) = (
            folder(from),
            profile(p),
            workspace(s),
            expected.map(folder),
            to.map(folder),
            folder(before),
        );
        let cmd = MoveFolderBefore {
            id,
            profile_id,
            workspace_id,
            expected_parent,
            parent,
            before,
        };
        let event = FolderMovedBefore {
            id,
            profile_id,
            workspace_id,
            expected_parent,
            parent,
            before,
        };
        assert_eq!(state.dispatch(cmd), Err(error));
        assert_eq!(state, initial);
        assert_eq!(state.reduce(event), Err(error));
        assert_eq!(state, initial);
    }
    state
        .dispatch(MoveFolder {
            id: folder(5),
            profile_id: profile(1),
            workspace_id: workspace(1),
            parent: None,
        })
        .unwrap();
    let changed = state.clone();
    assert_eq!(
        state.dispatch(drag(3, Some(1), Some(2), 5)),
        Err(FolderParentMismatch)
    );
    assert_eq!(state, changed);
}
