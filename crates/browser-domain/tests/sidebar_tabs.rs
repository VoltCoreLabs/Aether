use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateFolder, CreateProfile, CreateWorkspace, MoveFolder, OpenTab,
        OpenWindow, RestoreClosedTab, SetFolderCollapsed, SetSplit, SetTabFolder,
    },
    BrowserError::WindowNotFound,
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    split::{Axis, Split},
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
fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}
fn folder(n: u64) -> FolderId {
    FolderId::new(n).unwrap()
}

fn set_collapsed(state: &mut BrowserState, owner: u64, id: u64, collapsed: bool) {
    state
        .dispatch(SetFolderCollapsed {
            profile_id: profile(owner),
            workspace_id: space(owner),
            id: folder(id),
            collapsed,
        })
        .unwrap();
}

fn fixture() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        for command in [
            CreateProfile {
                id: profile(n),
                name: "Profile".into(),
            },
            CreateWorkspace {
                id: space(n),
                profile_id: profile(n),
                name: "Workspace".into(),
            },
            OpenWindow {
                id: window(n),
                profile_id: profile(n),
                workspace_id: space(n),
            },
        ] {
            state.dispatch(command).unwrap();
        }
    }
    for (n, owner, parent) in [(1, 1, None), (2, 1, Some(1)), (3, 1, None), (4, 2, None)] {
        state
            .dispatch(CreateFolder {
                id: folder(n),
                profile_id: profile(owner),
                workspace_id: space(owner),
                parent: parent.map(folder),
                name: "Folder".into(),
            })
            .unwrap();
    }
    for (n, w, f) in [
        (4, 1, None),
        (1, 1, Some(1)),
        (3, 1, Some(3)),
        (2, 1, Some(2)),
        (5, 2, Some(4)),
        (6, 2, None),
    ] {
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id: window(w),
            })
            .unwrap();
        if let Some(f) = f {
            state
                .dispatch(SetTabFolder {
                    window_id: window(w),
                    tab_id: tab(n),
                    folder_id: Some(folder(f)),
                })
                .unwrap();
        }
    }
    state
        .dispatch(ActivateTab {
            window_id: window(1),
            tab_id: tab(1),
        })
        .unwrap();
    state
        .dispatch(SetSplit {
            window_id: window(1),
            split: Split::new([tab(1), tab(2)], Axis::Horizontal, 60),
        })
        .unwrap();
    state
}

#[test]
fn a_collapsed_folder_hides_direct_and_descendant_tab_rows_but_not_its_header_or_active_view() {
    let mut state = fixture();
    let first = window(1);
    assert_eq!(
        state.visible_sidebar_tabs(first).unwrap(),
        [tab(4), tab(1), tab(3), tab(2)]
    );
    let pane_layout = state.window(first).unwrap().visible_layout();
    set_collapsed(&mut state, 1, 1, true);
    let before_read = state.clone();
    assert_eq!(state.visible_sidebar_tabs(first).unwrap(), [tab(4), tab(3)]);
    assert!(
        state
            .is_folder_visible(profile(1), space(1), folder(1))
            .unwrap()
    );
    assert!(
        !state
            .is_folder_visible(profile(1), space(1), folder(2))
            .unwrap()
    );
    assert_eq!(state.window(first).unwrap().visible_layout(), pane_layout);
    assert_eq!(state, before_read);
}

#[test]
fn current_reparenting_and_expansion_reveal_only_the_appropriate_tab_rows() {
    let mut state = fixture();
    let first = window(1);
    set_collapsed(&mut state, 1, 1, true);
    state
        .dispatch(MoveFolder {
            id: folder(2),
            profile_id: profile(1),
            workspace_id: space(1),
            parent: Some(folder(3)),
        })
        .unwrap();
    assert_eq!(
        state.visible_sidebar_tabs(first).unwrap(),
        [tab(4), tab(3), tab(2)]
    );

    set_collapsed(&mut state, 1, 2, true);
    set_collapsed(&mut state, 1, 1, false);
    assert_eq!(
        state.visible_sidebar_tabs(first).unwrap(),
        [tab(4), tab(1), tab(3)]
    );

    state
        .dispatch(SetTabFolder {
            window_id: first,
            tab_id: tab(2),
            folder_id: None,
        })
        .unwrap();
    assert_eq!(
        state.visible_sidebar_tabs(first).unwrap(),
        [tab(4), tab(1), tab(3), tab(2)]
    );
}

#[test]
fn closed_tabs_and_other_windows_are_not_sidebar_rows_of_this_window() {
    let mut state = fixture();
    let first = window(1);
    let second = window(2);
    assert_eq!(state.visible_sidebar_tabs(window(99)), Err(WindowNotFound));
    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: tab(2),
        })
        .unwrap();
    assert_eq!(
        state.window(first).unwrap().tab_folder(tab(2)),
        Some(folder(2))
    );
    assert_eq!(
        state.visible_sidebar_tabs(first).unwrap(),
        [tab(4), tab(1), tab(3)]
    );
    set_collapsed(&mut state, 1, 2, true);
    state
        .dispatch(RestoreClosedTab {
            window_id: first,
            tab_id: tab(2),
        })
        .unwrap();
    assert_eq!(
        state.visible_sidebar_tabs(first).unwrap(),
        [tab(4), tab(1), tab(3)]
    );
    assert_eq!(
        state.visible_sidebar_tabs(second).unwrap(),
        [tab(5), tab(6)]
    );
    set_collapsed(&mut state, 2, 4, true);
    assert_eq!(state.visible_sidebar_tabs(second).unwrap(), [tab(6)]);
    set_collapsed(&mut state, 1, 2, false);
    assert_eq!(
        state.visible_sidebar_tabs(first).unwrap(),
        [tab(4), tab(1), tab(3), tab(2)]
    );
}
