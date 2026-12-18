use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateFolder, CreateProfile, CreateWorkspace, MoveTab, OpenTab,
        OpenWindow, ReportWindowFocus, RestoreClosedTab, SetSplit, SetTabFolder, SetTabRangeFolder,
    },
    BrowserError::{FolderNotFound, FolderWorkspaceMismatch, InvalidTabRange},
    BrowserEvent::TabRangeFolderSet,
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    split::{Axis, Split},
};

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}
fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}
fn folder(n: u64) -> FolderId {
    FolderId::new(n).unwrap()
}

fn fixture() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: ProfileId::new(n).unwrap(),
                name: "Profile".into(),
            })
            .unwrap();
    }
    for (space, owner, folders) in [(1, 1, &[1, 2, 3][..]), (2, 1, &[4][..]), (3, 2, &[5][..])] {
        let workspace_id = WorkspaceId::new(space).unwrap();
        let profile_id = ProfileId::new(owner).unwrap();
        state
            .dispatch(CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Workspace".into(),
            })
            .unwrap();
        for &id in folders {
            state
                .dispatch(CreateFolder {
                    id: folder(id),
                    profile_id,
                    workspace_id,
                    parent: None,
                    name: "Folder".into(),
                })
                .unwrap();
        }
        state
            .dispatch(OpenWindow {
                id: window(space),
                profile_id,
                workspace_id,
            })
            .unwrap();
    }
    for n in 1..=6 {
        let own = match n {
            1..=4 => 1,
            5 => 2,
            _ => 3,
        };
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id: window(own),
            })
            .unwrap();
    }
    for (owner, n, f) in [
        (1, 1, 3),
        (1, 2, 1),
        (1, 3, 1),
        (1, 4, 3),
        (2, 5, 4),
        (3, 6, 5),
    ] {
        state
            .dispatch(SetTabFolder {
                window_id: window(owner),
                tab_id: tab(n),
                folder_id: Some(folder(f)),
            })
            .unwrap();
    }
    state
        .dispatch(ActivateTab {
            window_id: window(1),
            tab_id: tab(2),
        })
        .unwrap();
    state
        .dispatch(SetSplit {
            window_id: window(1),
            split: Split::new([tab(2), tab(3)], Axis::Horizontal, 60),
        })
        .unwrap();
    state
        .dispatch(ReportWindowFocus {
            window_id: window(1),
            focused: true,
        })
        .unwrap();
    state
}

#[test]
fn a_live_range_can_change_folders_then_return_to_root_as_one_event_each() {
    let mut state = fixture();
    let mut replay = fixture();
    assert_eq!(state, replay);
    let initial = state.clone();
    let first = window(1);
    let range = state.capture_tab_range(first, tab(3), tab(2)).unwrap();
    for folder_id in [Some(folder(2)), None] {
        let events = range.set_folder(&mut state, first, folder_id).unwrap();
        assert_eq!(
            events,
            [TabRangeFolderSet {
                window_id: first,
                tabs: vec![tab(2), tab(3)],
                folder_id
            }]
        );
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        let current = state.window(first).unwrap();
        let original = initial.window(first).unwrap();
        assert_eq!(current.tab_folder(tab(2)), folder_id);
        assert_eq!(current.tab_folder(tab(3)), folder_id);
        assert_eq!(current.tab_folder(tab(1)), Some(folder(3)));
        assert_eq!(current.tab_folder(tab(4)), Some(folder(3)));
        assert_eq!(current.tabs(), original.tabs());
        assert_eq!(current.active_tab(), original.active_tab());
        assert!(current.tabs_by_recency().eq(original.tabs_by_recency()));
        assert_eq!(current.split(), original.split());
        assert_eq!(state.focused_window(), initial.focused_window());
        assert_eq!(state.window(window(2)), initial.window(window(2)));
        assert_eq!(state.window(window(3)), initial.window(window(3)));
    }
}

#[test]
fn wrong_destination_window_and_malformed_ranges_do_not_move_even_the_first_tab() {
    let mut state = fixture();
    let before = state.clone();
    let first = window(1);
    let range = state.capture_tab_range(first, tab(2), tab(3)).unwrap();
    for (destination, error) in [
        (4, FolderWorkspaceMismatch),
        (5, FolderWorkspaceMismatch),
        (99, FolderNotFound),
    ] {
        let folder_id = Some(folder(destination));
        assert_eq!(range.set_folder(&mut state, first, folder_id), Err(error));
        assert_eq!(state, before);
        assert_eq!(
            state.reduce(TabRangeFolderSet {
                window_id: first,
                tabs: vec![tab(2), tab(3)],
                folder_id
            }),
            Err(error)
        );
        assert_eq!(state, before);
    }
    assert_eq!(
        range.set_folder(&mut state, window(2), None),
        Err(InvalidTabRange)
    );
    assert_eq!(state, before);
    let mut independent = fixture();
    assert_eq!(
        range.set_folder(&mut independent, first, None),
        Err(InvalidTabRange)
    );
    assert_eq!(independent, before);

    for tabs in [
        vec![],
        vec![2, 2],
        vec![3, 2],
        vec![1, 3],
        vec![1, 5, 3],
        vec![2, 3, 6],
    ] {
        let tabs: Vec<_> = tabs.into_iter().map(tab).collect();
        assert_eq!(
            state.dispatch(SetTabRangeFolder {
                window_id: first,
                tabs: tabs.clone(),
                folder_id: None
            }),
            Err(InvalidTabRange)
        );
        assert_eq!(state, before);
        assert_eq!(
            state.reduce(TabRangeFolderSet {
                window_id: first,
                tabs,
                folder_id: Some(folder(2))
            }),
            Err(InvalidTabRange)
        );
        assert_eq!(state, before);
    }
}

#[test]
fn a_restored_last_tab_cannot_reuse_the_previous_capture_even_at_the_same_position() {
    let mut state = fixture();
    let first = window(1);
    let range = state.capture_tab_range(first, tab(3), tab(4)).unwrap();
    let strip = state.window(first).unwrap().tabs().to_vec();
    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: tab(4),
        })
        .unwrap();
    state
        .dispatch(RestoreClosedTab {
            window_id: first,
            tab_id: tab(4),
        })
        .unwrap();
    assert_eq!(state.window(first).unwrap().tabs(), strip);
    let before = state.clone();
    assert_eq!(
        range.set_folder(&mut state, first, Some(folder(2))),
        Err(InvalidTabRange)
    );
    assert_eq!(state, before);

    state
        .capture_tab_range(first, tab(3), tab(4))
        .unwrap()
        .set_folder(&mut state, first, Some(folder(2)))
        .unwrap();
    let live = state.window(first).unwrap();
    assert_eq!(live.tab_folder(tab(3)), Some(folder(2)));
    assert_eq!(live.tab_folder(tab(4)), Some(folder(2)));
    assert_eq!(live.tab_folder(tab(2)), Some(folder(1)));
}

#[test]
fn validated_openings_must_still_form_the_same_contiguous_order() {
    let mut state = fixture();
    let first = window(1);
    let range = state.capture_tab_range(first, tab(2), tab(3)).unwrap();
    let mut shifted = state.clone();
    shifted
        .dispatch(MoveTab {
            window_id: first,
            tab_id: tab(4),
            before: Some(tab(2)),
        })
        .unwrap();
    range.set_folder(&mut shifted, first, None).unwrap();
    assert_eq!(
        shifted.window(first).unwrap().tabs(),
        &[tab(1), tab(4), tab(2), tab(3)]
    );
    assert_eq!(
        shifted.window(first).unwrap().tab_folder(tab(4)),
        Some(folder(3))
    );

    state
        .dispatch(MoveTab {
            window_id: first,
            tab_id: tab(4),
            before: Some(tab(3)),
        })
        .unwrap();
    let before = state.clone();
    assert_eq!(
        range.set_folder(&mut state, first, None),
        Err(InvalidTabRange)
    );
    assert_eq!(state, before);
}
