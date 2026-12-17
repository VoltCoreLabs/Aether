use browser_domain::{
    BrowserCommand::{
        CloseWindow, CreateFolder, CreatePrivateProfile, CreateProfile, CreateWorkspace, OpenTab,
        OpenWindow, ReportWindowFocus,
    },
    BrowserError::{DuplicateProfileId, DuplicateWorkspaceId, ProfileNotFound, WindowNotFound},
    BrowserEvent::{PrivateProfileCreated, ProfileCreated, WindowClosed, WorkspaceCreated},
    BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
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

fn folder(n: u64) -> FolderId {
    FolderId::new(n).unwrap()
}

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn setup() -> BrowserState {
    let mut state = BrowserState::default();
    for (n, private, spaces) in [
        (1, true, &[11, 12][..]),
        (2, false, &[21][..]),
        (3, true, &[31][..]),
    ] {
        let id = profile(n);
        let name = "Same".into();
        let create = if private {
            CreatePrivateProfile { id, name }
        } else {
            CreateProfile { id, name }
        };
        state.dispatch(create).unwrap();
        for &s in spaces {
            let workspace_id = space(s);
            state
                .dispatch(CreateWorkspace {
                    id: workspace_id,
                    profile_id: id,
                    name: "Space".into(),
                })
                .unwrap();
            for (f, parent) in [(s, None), (s + 100, Some(folder(s)))] {
                state
                    .dispatch(CreateFolder {
                        id: folder(f),
                        profile_id: id,
                        workspace_id,
                        parent,
                        name: "Folder".into(),
                    })
                    .unwrap();
            }
            let window_id = window(s);
            state
                .dispatch(OpenWindow {
                    id: window_id,
                    profile_id: id,
                    workspace_id,
                })
                .unwrap();
            state
                .dispatch(OpenTab {
                    id: tab(s),
                    window_id,
                })
                .unwrap();
        }
    }
    state
        .dispatch(ReportWindowFocus {
            window_id: window(21),
            focused: true,
        })
        .unwrap();
    state
}

fn assert_owner_retained(state: &BrowserState, owner: u64, s: u64) {
    assert!(state.profile(profile(owner)).is_some());
    assert_eq!(
        state.workspace(space(s)).unwrap().profile_id(),
        profile(owner)
    );
    assert_eq!(state.folder_children(space(s), None), &[folder(s)]);
    assert_eq!(
        state.folder_children(space(s), Some(folder(s))),
        &[folder(s + 100)]
    );
}

#[test]
fn the_last_private_window_discards_only_its_profile_and_replays_identically() {
    let mut state = setup();
    let mut replay = state.clone();
    let ordinary_window = state.window(window(21)).unwrap().clone();
    let other_private = state.window(window(31)).unwrap().clone();
    for n in [11, 12] {
        let window_id = window(n);
        let events = state.dispatch(CloseWindow { window_id }).unwrap();
        assert_eq!(events, vec![WindowClosed { window_id }]);
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        assert!(state.window(window_id).is_none());
        assert!(state.tab(tab(n)).is_none());
        assert_owner_retained(&state, 2, 21);
        assert_owner_retained(&state, 3, 31);
        assert_eq!(state.window(window(21)), Some(&ordinary_window));
        assert_eq!(state.window(window(31)), Some(&other_private));
        assert_eq!(state.focused_window(), Some(window(21)));
        if n == 11 {
            assert_owner_retained(&state, 1, 11);
            assert_owner_retained(&state, 1, 12);
            assert!(state.tab(tab(12)).is_some());
        }
    }
    assert!(state.profile(profile(1)).is_none());
    for id in [11, 12] {
        assert!(state.workspace(space(id)).is_none());
        assert!(state.folder(folder(id)).is_none());
        assert!(state.folder(folder(id + 100)).is_none());
        assert!(state.folder_children(space(id), None).is_empty());
        assert!(
            state
                .folder_children(space(id), Some(folder(id)))
                .is_empty()
        );
        assert_eq!(state.workspace_folders(space(id)).count(), 0);
    }
}

#[test]
fn regular_profiles_keep_their_metadata_when_their_last_window_closes() {
    let mut state = setup();
    state
        .dispatch(CloseWindow {
            window_id: window(21),
        })
        .unwrap();
    assert_owner_retained(&state, 2, 21);
    assert_owner_retained(&state, 1, 11);
    assert_owner_retained(&state, 3, 31);
    assert!(state.window(window(21)).is_none());
    assert!(state.tab(tab(21)).is_none());
    assert_eq!(state.focused_window(), None);
}

#[test]
fn a_finished_private_profile_does_not_accept_old_ids_or_events() {
    let mut state = setup();
    state
        .dispatch(CloseWindow {
            window_id: window(31),
        })
        .unwrap();
    let before = state.clone();
    assert_eq!(
        state.reduce(WindowClosed {
            window_id: window(31)
        }),
        Err(WindowNotFound)
    );
    assert_eq!(state, before);
    let id = profile(3);
    for command in [
        CreateProfile {
            id,
            name: "Later".into(),
        },
        CreatePrivateProfile {
            id,
            name: "Later".into(),
        },
    ] {
        assert_eq!(state.dispatch(command), Err(DuplicateProfileId));
        assert_eq!(state, before);
    }
    for event in [
        ProfileCreated {
            id,
            name: "Later".into(),
        },
        PrivateProfileCreated {
            id,
            name: "Later".into(),
        },
    ] {
        assert_eq!(state.reduce(event), Err(DuplicateProfileId));
        assert_eq!(state, before);
    }
    assert_eq!(
        state.dispatch(OpenWindow {
            id: window(42),
            profile_id: id,
            workspace_id: space(31)
        }),
        Err(ProfileNotFound)
    );
    assert_eq!(state, before);
}

#[test]
fn retired_private_workspace_ids_cannot_be_reused_in_this_runtime() {
    let mut state = setup();
    let mut replay = state.clone();
    let new_private = profile(4);
    for command in [
        CloseWindow {
            window_id: window(11),
        },
        CloseWindow {
            window_id: window(12),
        },
        CreatePrivateProfile {
            id: new_private,
            name: "Later".into(),
        },
    ] {
        for event in state.dispatch(command).unwrap() {
            replay.reduce(event).unwrap();
        }
    }
    assert_eq!(state, replay);

    for model in [&mut state, &mut replay] {
        let before = model.clone();
        for id in [space(11), space(12)] {
            assert!(model.workspace(id).is_none());
            assert_eq!(
                model.dispatch(CreateWorkspace {
                    id,
                    profile_id: profile(2),
                    name: "Space".into(),
                }),
                Err(DuplicateWorkspaceId)
            );
            assert_eq!(*model, before);
            assert_eq!(
                model.reduce(WorkspaceCreated {
                    id,
                    profile_id: new_private,
                    name: "Space".into(),
                }),
                Err(DuplicateWorkspaceId)
            );
            assert_eq!(*model, before);
        }
        assert_owner_retained(model, 2, 21);
        assert_owner_retained(model, 3, 31);
    }
    for event in state
        .dispatch(CreateWorkspace {
            id: space(41),
            profile_id: new_private,
            name: "Fresh".into(),
        })
        .unwrap()
    {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
}
