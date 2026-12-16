use browser_domain::{
    BrowserCommand::{CreateFolder, CreateProfile, CreateWorkspace, RenameFolder},
    BrowserError::{
        EmptyName, FolderNotFound, FolderWorkspaceMismatch, ProfileNotFound, WorkspaceNotFound,
        WorkspaceProfileMismatch,
    },
    BrowserEvent::FolderRenamed,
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
    for (owner, n) in [(1, 1), (1, 2), (2, 3)] {
        state
            .dispatch(CreateWorkspace {
                id: space(n),
                profile_id: profile(owner),
                name: "Workspace".into(),
            })
            .unwrap();
    }
    for (owner, workspace, id, parent) in [
        (1, 1, 1, None),
        (1, 1, 2, Some(1)),
        (1, 1, 3, Some(2)),
        (1, 2, 4, None),
        (2, 3, 5, None),
    ] {
        state
            .dispatch(CreateFolder {
                profile_id: profile(owner),
                workspace_id: space(workspace),
                id: folder(id),
                parent: parent.map(folder),
                name: "Notes".into(),
            })
            .unwrap();
    }
    state
}

#[test]
fn renaming_a_branch_only_changes_its_label_and_replays_identically() {
    let mut state = setup();
    let before = state.clone();
    let mut replay = state.clone();
    let profile_id = profile(1);
    let workspace_id = space(1);
    let id = folder(2);
    for name in ["  Проект  42\u{2003}", "Проект  42", "Notes"] {
        let events = state
            .dispatch(RenameFolder {
                id,
                profile_id,
                workspace_id,
                name: name.into(),
            })
            .unwrap();
        assert_eq!(
            events,
            vec![FolderRenamed {
                id,
                profile_id,
                workspace_id,
                name: name.into()
            }]
        );
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        let renamed = state.folder(id).unwrap();
        assert_eq!(renamed.name(), name.trim());
        assert_eq!(renamed.parent(), Some(folder(1)));
        assert_eq!(renamed.workspace_id(), workspace_id);
        for other in [1, 3, 4, 5].map(folder) {
            assert_eq!(state.folder(other), before.folder(other));
        }
    }
    assert_eq!(state, before);
}

#[test]
fn wrong_owners_missing_ids_and_blank_labels_are_rejected_without_changes() {
    let mut state = setup();
    let before = state.clone();
    for (owner, workspace, id, name, error) in [
        (9, 1, 2, "Label", ProfileNotFound),
        (1, 9, 2, "Label", WorkspaceNotFound),
        (2, 1, 2, "Label", WorkspaceProfileMismatch),
        (1, 2, 2, "Label", FolderWorkspaceMismatch),
        (1, 1, 5, "Label", FolderWorkspaceMismatch),
        (1, 1, 9, "Label", FolderNotFound),
        (1, 1, 2, " \t\u{2003}", EmptyName),
    ] {
        let profile_id = profile(owner);
        let workspace_id = space(workspace);
        let id = folder(id);
        assert_eq!(
            state.dispatch(RenameFolder {
                id,
                profile_id,
                workspace_id,
                name: name.into()
            }),
            Err(error)
        );
        assert_eq!(state, before);
        assert_eq!(
            state.reduce(FolderRenamed {
                id,
                profile_id,
                workspace_id,
                name: name.into()
            }),
            Err(error)
        );
        assert_eq!(state, before);
    }
}
