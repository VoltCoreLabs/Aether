use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateFolder, CreatePrivateProfile, CreateProfile, CreateWorkspace,
        MoveWorkspace, OpenTab, OpenWindow, RenameFolder, RestoreClosedTab, SetTabFolder,
    },
    BrowserError::{PrivateProfile, ProfileNotFound},
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    tab_search::TabContextHit,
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

fn fixture() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: profile(n),
                name: "Regular".into(),
            })
            .unwrap();
    }
    state
        .dispatch(CreatePrivateProfile {
            id: profile(3),
            name: "Private".into(),
        })
        .unwrap();
    for (s, p) in [(1, 1), (2, 1), (3, 2), (4, 3)] {
        state
            .dispatch(CreateWorkspace {
                id: space(s),
                profile_id: profile(p),
                name: "Project room".into(),
            })
            .unwrap();
    }
    for (n, s, p) in [(30, 2, 1), (11, 1, 1), (10, 1, 1), (40, 3, 2), (50, 4, 3)] {
        state
            .dispatch(OpenWindow {
                id: window(n),
                profile_id: profile(p),
                workspace_id: space(s),
            })
            .unwrap();
    }
    for (n, w) in [
        (5, 10),
        (1, 10),
        (3, 11),
        (7, 30),
        (4, 30),
        (8, 40),
        (9, 50),
        (6, 10),
    ] {
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id: window(w),
            })
            .unwrap();
    }
    for (n, s, p, parent, name) in [
        (1, 1, 1, None, "Клиенты"),
        (2, 1, 1, Some(1), "Archive"),
        (3, 2, 1, None, "клиенты"),
        (4, 3, 2, None, "Клиенты"),
        (5, 4, 3, None, "Клиенты"),
    ] {
        state
            .dispatch(CreateFolder {
                id: folder(n),
                profile_id: profile(p),
                workspace_id: space(s),
                parent: parent.map(folder),
                name: name.into(),
            })
            .unwrap();
    }
    for (w, t, f) in [
        (10, 5, 1),
        (10, 1, 2),
        (30, 7, 3),
        (40, 8, 4),
        (50, 9, 5),
        (10, 6, 1),
    ] {
        state
            .dispatch(SetTabFolder {
                window_id: window(w),
                tab_id: tab(t),
                folder_id: Some(folder(f)),
            })
            .unwrap();
    }
    state
        .dispatch(CloseTab {
            window_id: window(10),
            tab_id: tab(6),
        })
        .unwrap();
    state
}

fn hit(s: u64, w: u64, t: u64, f: Option<u64>) -> TabContextHit {
    TabContextHit {
        workspace_id: space(s),
        window_id: window(w),
        tab_id: tab(t),
        folder_id: f.map(folder),
    }
}

#[test]
fn context_queries_return_only_open_tabs_in_the_selected_regular_profile() {
    let state = fixture();
    let before = state.clone();
    assert_eq!(
        state
            .find_open_tabs_by_context(profile(1), " КЛИЕНТ ")
            .unwrap(),
        [hit(1, 10, 5, Some(1)), hit(2, 30, 7, Some(3))]
    );
    assert_eq!(
        state
            .find_open_tabs_by_context(profile(2), "клиенты")
            .unwrap(),
        [hit(3, 40, 8, Some(4))]
    );
    assert_eq!(
        state.find_open_tabs_by_context(profile(3), "Project"),
        Err(PrivateProfile)
    );
    assert_eq!(
        state.find_open_tabs_by_context(profile(9), "Project"),
        Err(ProfileNotFound)
    );
    assert!(
        state
            .find_open_tabs_by_context(profile(1), " New Tab ")
            .unwrap()
            .is_empty()
    );
    assert!(
        state
            .find_open_tabs_by_context(profile(1), " \t ")
            .unwrap()
            .is_empty()
    );
    assert_eq!(state, before);
}

#[test]
fn equal_context_labels_follow_workspace_window_and_strip_order_not_recency() {
    let mut state = fixture();
    state
        .dispatch(MoveWorkspace {
            profile_id: profile(1),
            workspace_id: space(2),
            before: Some(space(1)),
        })
        .unwrap();
    state
        .dispatch(ActivateTab {
            window_id: window(30),
            tab_id: tab(7),
        })
        .unwrap();
    assert_eq!(
        state
            .find_open_tabs_by_context(profile(1), "PROJECT room")
            .unwrap(),
        [
            hit(2, 30, 7, Some(3)),
            hit(2, 30, 4, None),
            hit(1, 10, 5, Some(1)),
            hit(1, 10, 1, Some(2)),
            hit(1, 11, 3, None),
        ]
    );
}

#[test]
fn matches_use_the_current_direct_folder_instead_of_an_index_or_ancestor() {
    let mut state = fixture();
    assert_eq!(
        state
            .find_open_tabs_by_context(profile(1), "Archive")
            .unwrap(),
        [hit(1, 10, 1, Some(2))]
    );
    state
        .dispatch(RenameFolder {
            id: folder(1),
            profile_id: profile(1),
            workspace_id: space(1),
            name: "Suppliers".into(),
        })
        .unwrap();
    assert_eq!(
        state
            .find_open_tabs_by_context(profile(1), "клиенты")
            .unwrap(),
        [hit(2, 30, 7, Some(3))]
    );
    assert_eq!(
        state
            .find_open_tabs_by_context(profile(1), "Suppliers")
            .unwrap(),
        [hit(1, 10, 5, Some(1))]
    );
    state
        .dispatch(RestoreClosedTab {
            window_id: window(10),
            tab_id: tab(6),
        })
        .unwrap();
    assert_eq!(
        state
            .find_open_tabs_by_context(profile(1), "Suppliers")
            .unwrap(),
        [hit(1, 10, 5, Some(1)), hit(1, 10, 6, Some(1))]
    );
}
