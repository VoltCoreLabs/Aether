use browser_domain::{
    BrowserCommand::{
        CreateFolder, CreatePrivateProfile, CreateProfile, CreateWorkspace, MoveWorkspace, OpenTab,
        OpenWindow, RemoveEmptyFolder, ReorderFolder, SetFolderCollapsed,
    },
    BrowserError::{DuplicateFolderId, PrivateProfile},
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
    session::{BoundLayoutError, RestoreLayoutError},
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

fn window() -> WindowId {
    WindowId::new(50).unwrap()
}

fn init(owner: u64, private: bool) -> BrowserState {
    let mut state = BrowserState::default();
    let id = profile(owner);
    let name = "Profile".into();
    state
        .dispatch(if private {
            CreatePrivateProfile { id, name }
        } else {
            CreateProfile { id, name }
        })
        .unwrap();
    for n in [5, 6, 8] {
        state
            .dispatch(CreateWorkspace {
                id: space(n),
                profile_id: id,
                name: "Workspace".into(),
            })
            .unwrap();
    }
    state
}

fn add(
    state: &mut BrowserState,
    owner: u64,
    workspace: u64,
    id: u64,
    parent: Option<u64>,
    name: &str,
) {
    state
        .dispatch(CreateFolder {
            id: folder(id),
            profile_id: profile(owner),
            workspace_id: space(workspace),
            parent: parent.map(folder),
            name: name.into(),
        })
        .unwrap();
}

fn source(with_window: bool) -> BrowserState {
    let mut state = init(1, false);
    add(&mut state, 1, 5, 20, None, "Other root");
    add(&mut state, 1, 5, 40, None, "Root");
    add(&mut state, 1, 5, 17, Some(40), "Child");
    add(&mut state, 1, 5, 9, Some(40), "Sibling");
    add(&mut state, 1, 5, 22, Some(17), "Grandchild");
    add(
        &mut state,
        1,
        6,
        10,
        None,
        "Folder in a workspace without windows",
    );
    state
        .dispatch(ReorderFolder {
            id: folder(40),
            profile_id: profile(1),
            workspace_id: space(5),
            parent: None,
            before: Some(folder(20)),
        })
        .unwrap();
    for id in [40, 17] {
        state
            .dispatch(SetFolderCollapsed {
                id: folder(id),
                profile_id: profile(1),
                workspace_id: space(5),
                collapsed: true,
            })
            .unwrap();
    }
    if with_window {
        state
            .dispatch(OpenWindow {
                id: window(),
                profile_id: profile(1),
                workspace_id: space(5),
            })
            .unwrap();
        state
            .dispatch(OpenTab {
                window_id: window(),
                id: TabId::new(51).unwrap(),
            })
            .unwrap();
    }
    state
}

fn assert_tree(model: &BrowserState, owner: u64) {
    assert_eq!(model.folder_children(space(5), None), [40, 20].map(folder));
    assert_eq!(
        model.folder_children(space(5), Some(folder(40))),
        [17, 9].map(folder)
    );
    assert_eq!(
        model.folder_children(space(5), Some(folder(17))),
        &[folder(22)]
    );
    assert_eq!(model.folder_children(space(6), None), &[folder(10)]);
    assert_eq!(model.folder(folder(40)).unwrap().name(), "Root");
    assert!(model.folder(folder(40)).unwrap().is_collapsed());
    assert!(model.folder(folder(17)).unwrap().is_collapsed());
    assert!(!model.folder(folder(9)).unwrap().is_collapsed());
    assert_eq!(model.folder(folder(22)).unwrap().parent(), Some(folder(17)));
    assert!(
        !model
            .is_folder_visible(profile(owner), space(5), folder(22))
            .unwrap()
    );
}

fn binding(state: &BrowserState, owner: u64) -> ProfileBindings {
    let id = ProfileStorageId::from_uuid_bits(1).unwrap();
    ProfileCatalog::from_entries([(id, "Profile".into())])
        .unwrap()
        .bind_profiles(state, [(id, profile(owner))])
        .unwrap()
}

#[test]
fn full_snapshot_round_trips_folder_order_collapse_and_windows() {
    let owner = profile(1);
    let saved = source(true).profile_layout(owner).unwrap();
    let mut current = init(1, false);
    current.restore_profile_snapshot(owner, &saved).unwrap();

    assert_tree(&current, 1);
    assert!(current.window(window()).is_some());
    assert_eq!(current.profile_layout(owner).unwrap(), saved);
}

#[test]
fn folder_only_snapshot_restores_to_the_same_bound_storage_without_overwriting() {
    let original = source(false);
    let saved = original
        .capture_bound_profile_layout(&binding(&original, 1), profile(1))
        .unwrap();
    let mut current = init(9, false);
    add(&mut current, 9, 8, 99, None, "Keep this folder");
    let current_binding = binding(&current, 9);

    current
        .restore_bound_profile_layout(&current_binding, profile(9), &saved)
        .unwrap();
    assert_tree(&current, 9);
    assert_eq!(current.folder_children(space(8), None), &[folder(99)]);
    assert!(
        current
            .profile_layout(profile(9))
            .unwrap()
            .windows()
            .is_empty()
    );

    let restored = current.clone();
    current
        .restore_bound_profile_layout(&current_binding, profile(9), &saved)
        .unwrap();
    assert_eq!(current, restored);
}

#[test]
fn a_late_collision_with_another_profile_rolls_back_the_entire_restore() {
    let owner = profile(1);
    let saved = source(true).profile_layout(owner).unwrap();
    let mut current = init(1, false);
    current
        .dispatch(CreateProfile {
            id: profile(3),
            name: "Other".into(),
        })
        .unwrap();
    current
        .dispatch(CreateWorkspace {
            id: space(99),
            profile_id: profile(3),
            name: "Other workspace".into(),
        })
        .unwrap();
    add(&mut current, 3, 99, 10, None, "Other profile folder");

    let before = current.clone();
    assert_eq!(
        current.restore_profile_snapshot(owner, &saved),
        Err(RestoreLayoutError::Domain(DuplicateFolderId))
    );
    assert_eq!(current, before);
}

#[test]
fn a_different_target_tree_is_not_overwritten_and_the_windows_only_api_is_unchanged() {
    let owner = profile(1);
    let saved = source(true).profile_layout(owner).unwrap();
    let mut current = init(1, false);
    add(&mut current, 1, 5, 90, None, "Already here");

    let before = current.clone();
    assert_eq!(
        current.restore_profile_snapshot(owner, &saved),
        Err(RestoreLayoutError::FolderLayoutConflict(space(5)))
    );
    assert_eq!(current, before);
    current
        .restore_profile_layout(owner, saved.windows())
        .unwrap();
    assert_eq!(current.folder_children(space(5), None), &[folder(90)]);
    assert!(current.window(window()).is_some());
}

#[test]
fn folder_metadata_does_not_open_a_private_capture_or_restore_path() {
    let owner = profile(1);
    let saved = source(false).profile_layout(owner).unwrap();
    let mut private = init(1, true);
    add(&mut private, 1, 5, 90, None, "Private");
    let before = private.clone();
    assert_eq!(private.profile_layout(owner), Err(PrivateProfile));
    assert_eq!(
        private.restore_profile_snapshot(owner, &saved),
        Err(RestoreLayoutError::Domain(PrivateProfile))
    );
    assert_eq!(private, before);
}

#[test]
fn restoring_a_pre_deletion_bound_snapshot_rejects_the_retired_leaf_atomically() {
    let owner = profile(1);
    let private_owner = profile(2);
    let leaf = folder(61);
    let mut live = init(1, false);
    for command in [
        CreatePrivateProfile {
            id: private_owner,
            name: "Private".into(),
        },
        CreateWorkspace {
            id: space(20),
            profile_id: private_owner,
            name: "Private space".into(),
        },
    ] {
        live.dispatch(command).unwrap();
    }
    add(&mut live, 2, 20, 20, None, "Private neighbor");
    let bindings = binding(&live, 1);
    let mut control = live.clone();

    add(&mut live, 1, 6, 61, None, "The only saved leaf");
    let mut capture = live.clone();
    // The capture clone preserves the live profile opening. The window and
    // workspace reorder exist only in this clone, so the target can stage both.
    let tab = TabId::new(51).unwrap();
    for command in [
        MoveWorkspace {
            profile_id: owner,
            workspace_id: space(6),
            before: Some(space(5)),
        },
        OpenWindow {
            id: window(),
            profile_id: owner,
            workspace_id: space(6),
        },
        OpenTab {
            id: tab,
            window_id: window(),
        },
    ] {
        capture.dispatch(command).unwrap();
    }
    let saved = capture
        .capture_bound_profile_layout(&bindings, owner)
        .unwrap();

    // The same snapshot and binding can restore into the same opening when
    // it has never used this FolderId; the unrelated private tree stays outside.
    control
        .restore_bound_profile_layout(&bindings, owner, &saved)
        .unwrap();
    assert_eq!(control.window(window()).unwrap().active_tab(), Some(tab));
    assert_eq!(
        control.profile(owner).unwrap().workspace_ids(),
        [6, 5, 8].map(space)
    );
    assert_eq!(control.folder_children(space(6), None), &[leaf]);
    assert_eq!(control.folder_children(space(20), None), &[folder(20)]);

    live.dispatch(RemoveEmptyFolder {
        id: leaf,
        profile_id: owner,
        workspace_id: space(6),
    })
    .unwrap();
    assert!(live.folder_children(space(6), None).is_empty());
    assert!(live.window(window()).is_none());
    let before = live.clone();
    assert_eq!(
        live.restore_bound_profile_layout(&bindings, owner, &saved),
        Err(BoundLayoutError::Restore(RestoreLayoutError::Domain(
            DuplicateFolderId
        )))
    );
    assert_eq!(live, before);
    assert_eq!(
        live.profile(owner).unwrap().workspace_ids(),
        [5, 6, 8].map(space)
    );
    assert_eq!(live.profile_layout(private_owner), Err(PrivateProfile));
    assert_eq!(live.folder_children(space(20), None), &[folder(20)]);
    assert_eq!(
        live.dispatch(CreateFolder {
            id: leaf,
            profile_id: owner,
            workspace_id: space(6),
            parent: None,
            name: "Cannot reuse".into(),
        }),
        Err(DuplicateFolderId)
    );
    assert_eq!(live, before);
    add(&mut live, 1, 6, 62, None, "Fresh leaf");
    assert_eq!(live.folder_children(space(6), None), &[folder(62)]);
}
