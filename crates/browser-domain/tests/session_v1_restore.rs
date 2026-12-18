use std::num::NonZeroU128;

use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CloseWindow, CreateFolder, CreatePrivateProfile, CreateProfile,
        CreateWorkspace, MoveWorkspace, OpenTab, OpenWindow, RemoveEmptyFolder,
        RemoveEmptyWorkspace, ReportWindowFocus, SetFolderCollapsed, SetSplit, SetTabFolder,
    },
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
    registry::Registry,
    session::{
        RestoreLayoutError, SessionV1RestoreError,
        codec::{SessionV1, WorkspaceAnchor, decode_session_v1},
    },
    split::{Axis, Split},
};

const WORK: u128 = 101;
const EMPTY: u128 = 102;

fn id(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn wspace(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}

fn owner() -> ProfileStorageId {
    ProfileStorageId::from_uuid_bits(41).unwrap()
}

fn binding(state: &BrowserState, live: ProfileId, storage: ProfileStorageId) -> ProfileBindings {
    ProfileCatalog::from_entries([(storage, "Fixture".into())])
        .unwrap()
        .bind_profiles(state, [(storage, live)])
        .unwrap()
}

fn open_profile(n: u64, private: bool) -> BrowserState {
    let mut state = BrowserState::default();
    let command = if private {
        CreatePrivateProfile {
            id: id(n),
            name: "Same".into(),
        }
    } else {
        CreateProfile {
            id: id(n),
            name: "Same".into(),
        }
    };
    state.dispatch(command).unwrap();
    state
}

fn add_space(
    state: &mut BrowserState,
    bindings: &ProfileBindings,
    live: ProfileId,
    space: WorkspaceId,
    key: u128,
    name: &str,
) {
    let storage = bindings.storage_id_in(state, live).unwrap();
    state
        .create_catalog_workspace(
            bindings,
            live,
            space,
            name.into(),
            (storage, NonZeroU128::new(key).unwrap()),
        )
        .unwrap();
}

fn encode(state: &BrowserState, bindings: &ProfileBindings, profile: ProfileId) -> Vec<u8> {
    let anchors = state
        .profile(profile)
        .unwrap()
        .workspace_ids()
        .iter()
        .map(|&space| {
            let (storage, key) = state
                .workspace_catalog_anchor(bindings, profile, space)
                .unwrap()
                .unwrap();
            assert_eq!(storage, owner());
            (space, WorkspaceAnchor::new(key.get()).unwrap())
        })
        .collect::<Vec<_>>();
    state
        .encode_session_v1(bindings, profile, &anchors)
        .unwrap()
}

fn source() -> (BrowserState, ProfileBindings, Vec<u8>) {
    let p = id(1);
    let mut state = open_profile(p.get(), false);
    let bindings = binding(&state, p, owner());
    let (work, empty) = (wspace(10), wspace(20));
    add_space(&mut state, &bindings, p, work, WORK, "Old title");
    add_space(&mut state, &bindings, p, empty, EMPTY, "Empty");
    let (first, second) = (WindowId::new(100).unwrap(), WindowId::new(200).unwrap());
    let [a, b, c, closed] = [101, 102, 103, 104].map(|n| TabId::new(n).unwrap());
    let [root, child] = [101, 102].map(|n| FolderId::new(n).unwrap());
    for command in [
        MoveWorkspace {
            profile_id: p,
            workspace_id: empty,
            before: Some(work),
        },
        OpenWindow {
            id: first,
            profile_id: p,
            workspace_id: work,
        },
        OpenWindow {
            id: second,
            profile_id: p,
            workspace_id: work,
        },
        OpenTab {
            id: a,
            window_id: first,
        },
        OpenTab {
            id: b,
            window_id: first,
        },
        OpenTab {
            id: c,
            window_id: first,
        },
        OpenTab {
            id: closed,
            window_id: first,
        },
        CreateFolder {
            id: root,
            profile_id: p,
            workspace_id: work,
            parent: None,
            name: "Работа".into(),
        },
        CreateFolder {
            id: child,
            profile_id: p,
            workspace_id: work,
            parent: Some(root),
            name: "Nested".into(),
        },
        SetFolderCollapsed {
            id: root,
            profile_id: p,
            workspace_id: work,
            collapsed: true,
        },
        SetTabFolder {
            window_id: first,
            tab_id: a,
            folder_id: Some(child),
        },
        SetTabFolder {
            window_id: first,
            tab_id: closed,
            folder_id: Some(child),
        },
        CloseTab {
            window_id: first,
            tab_id: closed,
        },
        SetSplit {
            window_id: first,
            split: Split::new([a, b], Axis::Vertical, 37),
        },
        ActivateTab {
            window_id: first,
            tab_id: a,
        },
        ActivateTab {
            window_id: first,
            tab_id: c,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    let bytes = encode(&state, &bindings, p);
    (state, bindings, bytes)
}

fn target(n: u64, storage: ProfileStorageId) -> (BrowserState, ProfileBindings) {
    let mut state = open_profile(n, false);
    let p = id(n);
    let bindings = binding(&state, p, storage);
    add_space(&mut state, &bindings, p, wspace(30), WORK, "Renamed");
    add_space(&mut state, &bindings, p, wspace(40), EMPTY, "Still empty");
    (state, bindings)
}

fn neighbor(state: &mut BrowserState) -> (ProfileId, WorkspaceId) {
    let profile_id = id(2);
    let workspace_id = wspace(42);
    state
        .dispatch(CreateProfile {
            id: profile_id,
            name: "Neighbor".into(),
        })
        .unwrap();
    let catalog = binding(
        state,
        profile_id,
        ProfileStorageId::from_uuid_bits(42).unwrap(),
    );
    // The same key bits in another durable owner say nothing about this restore.
    add_space(state, &catalog, profile_id, workspace_id, WORK, "Neighbor");
    (profile_id, workspace_id)
}

fn unchanged(
    state: &mut BrowserState,
    bindings: &ProfileBindings,
    profile_id: ProfileId,
    session: &SessionV1,
    error: SessionV1RestoreError,
) {
    let before = state.clone();
    assert_eq!(
        state.restore_session_v1(bindings, profile_id, session),
        Err(error)
    );
    assert_eq!(*state, before);
}

#[test]
fn cold_restore_remaps_complete_topology_and_only_offers_a_lazy_candidate() {
    let (_, _, bytes) = source();
    let decoded = decode_session_v1(&bytes, owner()).unwrap();
    let p = id(9);
    let (mut state, bindings) = target(p.get(), owner());
    let (other, workspace) = neighbor(&mut state);
    let existing_window = WindowId::new(500).unwrap();
    let existing_tab = TabId::new(501).unwrap();
    let live_folder = FolderId::new(599).unwrap();
    let retired = FolderId::new(600).unwrap();
    for command in [
        OpenWindow {
            id: existing_window,
            profile_id: other,
            workspace_id: workspace,
        },
        OpenTab {
            id: existing_tab,
            window_id: existing_window,
        },
        ReportWindowFocus {
            window_id: existing_window,
            focused: true,
        },
        CreateFolder {
            id: live_folder,
            profile_id: other,
            workspace_id: workspace,
            parent: None,
            name: "Existing".into(),
        },
        CreateFolder {
            id: retired,
            profile_id: other,
            workspace_id: workspace,
            parent: None,
            name: "Retired".into(),
        },
        RemoveEmptyFolder {
            id: retired,
            profile_id: other,
            workspace_id: workspace,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    let other_before = state.profile_layout(other).unwrap();
    state.restore_session_v1(&bindings, p, &decoded).unwrap();
    assert_eq!(encode(&state, &bindings, p), bytes);
    assert_eq!(state.profile_layout(other).unwrap(), other_before);
    assert_eq!(state.focused_window(), Some(existing_window));
    assert_eq!(
        state.profile(p).unwrap().workspace_ids(),
        [wspace(40), wspace(30)]
    );
    assert_eq!(state.workspace(wspace(30)).unwrap().name(), "Renamed");

    let layout = state.profile_layout(p).unwrap();
    let [first, second] = layout.windows() else {
        panic!("exact window order");
    };
    assert!(first.id > existing_window && second.id > first.id);
    assert_eq!(first.workspace_id, wspace(30));
    assert!(second.tabs.is_empty());
    assert!(
        first
            .tabs
            .iter()
            .chain(&first.recently_closed)
            .all(|&tab| tab > existing_tab)
    );
    let actual = state.window(first.id).unwrap();
    let root = state.folder_children(wspace(30), None)[0];
    assert!(root > retired);
    let child = state.folder_children(wspace(30), Some(root))[0];
    assert_eq!(state.folder(root).unwrap().name(), "Работа");
    assert!(state.folder(root).unwrap().is_collapsed());
    assert_eq!(actual.tab_folder(first.recently_closed[0]), Some(child));
    assert!(state.tab(first.recently_closed[0]).is_none());
    let registry = Registry::default();
    assert!(
        layout
            .lazy_candidates(&state, &registry)
            .eq([(first.id, first.tabs[2])])
    );
    assert!(registry.for_tab(first.tabs[2]).is_none());
}

#[test]
fn stale_private_or_foreign_profile_cannot_authorize_restore() {
    let (_, source_bindings, bytes) = source();
    let session = decode_session_v1(&bytes, owner()).unwrap();
    // Same numeric ProfileId, names, and owner UUID are not a live binding.
    let (mut stale, _) = target(1, owner());
    unchanged(
        &mut stale,
        &source_bindings,
        id(1),
        &session,
        SessionV1RestoreError::UnverifiedBinding,
    );

    let mut private = open_profile(1, true);
    unchanged(
        &mut private,
        &source_bindings,
        id(1),
        &session,
        SessionV1RestoreError::UnverifiedBinding,
    );

    let wrong_storage = ProfileStorageId::from_uuid_bits(55).unwrap();
    let (mut foreign, wrong_bindings) = target(9, wrong_storage);
    unchanged(
        &mut foreign,
        &wrong_bindings,
        id(9),
        &session,
        SessionV1RestoreError::DifferentStorage,
    );
}

#[test]
fn extra_unanchored_or_retired_workspace_refuses_the_complete_snapshot() {
    let (_, _, bytes) = source();
    let session = decode_session_v1(&bytes, owner()).unwrap();
    let p = id(9);
    let (mut state, bindings) = target(p.get(), owner());
    state
        .dispatch(CreateWorkspace {
            id: wspace(56),
            profile_id: p,
            name: "Extra".into(),
        })
        .unwrap();
    unchanged(
        &mut state,
        &bindings,
        p,
        &session,
        SessionV1RestoreError::AnchorSetMismatch,
    );
    state
        .dispatch(RemoveEmptyWorkspace {
            profile_id: p,
            workspace_id: wspace(40),
        })
        .unwrap();
    unchanged(
        &mut state,
        &bindings,
        p,
        &session,
        SessionV1RestoreError::AnchorSetMismatch,
    );
    state
        .dispatch(RemoveEmptyWorkspace {
            profile_id: p,
            workspace_id: wspace(56),
        })
        .unwrap();
    add_space(&mut state, &bindings, p, wspace(57), 103, "Replacement");
    unchanged(
        &mut state,
        &bindings,
        p,
        &session,
        SessionV1RestoreError::AnchorSetMismatch,
    );
}

#[test]
fn prior_windows_and_folder_trees_are_not_overwritten_or_matched_by_name() {
    let (_, _, bytes) = source();
    let session = decode_session_v1(&bytes, owner()).unwrap();
    let p = id(9);
    let (mut state, bindings) = target(p.get(), owner());
    let window = WindowId::new(100).unwrap();
    state
        .dispatch(OpenWindow {
            id: window,
            profile_id: p,
            workspace_id: wspace(30),
        })
        .unwrap();
    unchanged(
        &mut state,
        &bindings,
        p,
        &session,
        SessionV1RestoreError::Restore(RestoreLayoutError::ProfileHasWindows(p)),
    );
    state.dispatch(CloseWindow { window_id: window }).unwrap();
    state
        .dispatch(CreateFolder {
            id: FolderId::new(101).unwrap(),
            profile_id: p,
            workspace_id: wspace(30),
            parent: None,
            name: "Работа".into(),
        })
        .unwrap();
    unchanged(
        &mut state,
        &bindings,
        p,
        &session,
        SessionV1RestoreError::TargetHasFolders(wspace(30)),
    );
}

#[test]
fn partial_id_reservations_leave_all_namespaces_unchanged_on_exhaustion() {
    let (_, _, bytes) = source();
    let session = decode_session_v1(&bytes, owner()).unwrap();
    let p = id(9);
    for failure in [
        SessionV1RestoreError::WindowIdExhausted,
        SessionV1RestoreError::TabIdExhausted,
        SessionV1RestoreError::FolderIdExhausted,
    ] {
        let (mut state, bindings) = target(p.get(), owner());
        let (profile_id, workspace_id) = neighbor(&mut state);
        let window_id = WindowId::new(if failure == SessionV1RestoreError::WindowIdExhausted {
            u64::MAX - 1
        } else {
            20
        })
        .unwrap();
        state
            .dispatch(OpenWindow {
                id: window_id,
                profile_id,
                workspace_id,
            })
            .unwrap();
        if failure == SessionV1RestoreError::TabIdExhausted {
            state
                .dispatch(OpenTab {
                    id: TabId::new(u64::MAX - 2).unwrap(),
                    window_id,
                })
                .unwrap();
        }
        if failure == SessionV1RestoreError::FolderIdExhausted {
            let id = FolderId::new(u64::MAX - 1).unwrap();
            state
                .dispatch(CreateFolder {
                    id,
                    profile_id,
                    workspace_id,
                    parent: None,
                    name: "Retired".into(),
                })
                .unwrap();
            state
                .dispatch(RemoveEmptyFolder {
                    id,
                    profile_id,
                    workspace_id,
                })
                .unwrap();
        }
        unchanged(&mut state, &bindings, p, &session, failure);
    }
}
