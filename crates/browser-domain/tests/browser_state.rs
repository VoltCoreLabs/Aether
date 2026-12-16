use browser_domain::{
    BrowserCommand, BrowserError, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
};

fn profile(state: &mut BrowserState) -> ProfileId {
    let profile_id = ProfileId::new(1).unwrap();
    state
        .dispatch(BrowserCommand::CreateProfile {
            id: profile_id,
            name: "Default".into(),
        })
        .unwrap();
    profile_id
}

fn workspace(state: &mut BrowserState, profile_id: ProfileId) -> WorkspaceId {
    let workspace_id = WorkspaceId::new(1).unwrap();
    state
        .dispatch(BrowserCommand::CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Personal".into(),
        })
        .unwrap();
    workspace_id
}

#[test]
fn close_is_replayable_and_returns_to_mru_without_crossing_windows() {
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let workspace_id = workspace(&mut state, profile_id);
    let window_id = WindowId::new(1).unwrap();
    let other = WindowId::new(2).unwrap();
    for id in [window_id, other] {
        state
            .dispatch(BrowserCommand::OpenWindow {
                id,
                profile_id,
                workspace_id,
            })
            .unwrap();
    }
    let [a, b, c, d] = [1, 2, 3, 4].map(|n| TabId::new(n).unwrap());
    for id in [a, b, c, d] {
        state
            .dispatch(BrowserCommand::OpenTab { id, window_id })
            .unwrap();
    }
    for tab_id in [c, b, c] {
        state
            .dispatch(BrowserCommand::ActivateTab { window_id, tab_id })
            .unwrap();
    }
    let before = state.clone();
    assert_eq!(
        state.dispatch(BrowserCommand::CloseTab {
            window_id: other,
            tab_id: c
        }),
        Err(BrowserError::TabNotInWindow)
    );
    assert_eq!(state, before);
    let mut replay = before;
    for (tab_id, expected) in [(d, Some(c)), (c, Some(b)), (b, Some(a)), (a, None)] {
        let events = state
            .dispatch(BrowserCommand::CloseTab { window_id, tab_id })
            .unwrap();
        for event in events {
            replay.reduce(event).unwrap();
        }
        assert_eq!(state, replay);
        assert_eq!(state.window(window_id).unwrap().active_tab(), expected);
        assert!(state.tab(tab_id).is_none());
        assert_eq!(
            state.dispatch(BrowserCommand::CloseTab { window_id, tab_id }),
            Err(BrowserError::TabNotFound)
        );
    }
    assert_eq!(
        state.window(window_id).unwrap().recently_closed(),
        &[a, b, c, d]
    );
    assert!(state.window(other).unwrap().recently_closed().is_empty());
}

#[test]
fn creates_a_consistent_window_and_activates_its_first_tab() {
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let workspace_id = workspace(&mut state, profile_id);
    let window_id = WindowId::new(1).unwrap();
    let tab_id = TabId::new(1).unwrap();

    state
        .dispatch(BrowserCommand::OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        })
        .unwrap();
    state
        .dispatch(BrowserCommand::OpenTab {
            id: tab_id,
            window_id,
        })
        .unwrap();

    let window = state.window(window_id).unwrap();
    assert_eq!(window.tabs(), &[tab_id]);
    assert_eq!(window.active_tab(), Some(tab_id));
    assert_eq!(state.tab(tab_id).unwrap().window_id(), window_id);

    let second_tab = TabId::new(2).unwrap();
    state
        .dispatch(BrowserCommand::OpenTab {
            id: second_tab,
            window_id,
        })
        .unwrap();
    state
        .dispatch(BrowserCommand::ActivateTab { window_id, tab_id })
        .unwrap();
    assert_eq!(state.window(window_id).unwrap().active_tab(), Some(tab_id));
}

#[test]
fn commands_emit_replayable_events() {
    let command = BrowserCommand::CreateProfile {
        id: ProfileId::new(1).unwrap(),
        name: " Default ".into(),
    };
    let mut state = BrowserState::default();
    let events = state.dispatch(command).unwrap();
    assert_eq!(
        events,
        vec![browser_domain::BrowserEvent::ProfileCreated {
            id: ProfileId::new(1).unwrap(),
            name: " Default ".into(),
        }]
    );

    let mut replayed = BrowserState::default();
    for event in events {
        replayed.reduce(event).unwrap();
    }
    assert_eq!(replayed, state);
    assert_eq!(
        state.profile(ProfileId::new(1).unwrap()).unwrap().name(),
        "Default"
    );
}

#[test]
fn rejects_workspace_from_a_different_profile() {
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let other_profile_id = ProfileId::new(2).unwrap();
    state
        .dispatch(BrowserCommand::CreateProfile {
            id: other_profile_id,
            name: "Work".into(),
        })
        .unwrap();
    let workspace_id = workspace(&mut state, profile_id);

    let before = state.clone();
    let error = state
        .dispatch(BrowserCommand::OpenWindow {
            id: WindowId::new(1).unwrap(),
            profile_id: other_profile_id,
            workspace_id,
        })
        .unwrap_err();
    assert_eq!(error, BrowserError::WorkspaceProfileMismatch);
    assert_eq!(state, before, "a rejected command must be atomic");
}

#[test]
fn rejects_activation_of_tab_in_another_window() {
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let workspace_id = workspace(&mut state, profile_id);
    let first_window = WindowId::new(1).unwrap();
    let second_window = WindowId::new(2).unwrap();
    let tab_id = TabId::new(1).unwrap();
    for window_id in [first_window, second_window] {
        state
            .dispatch(BrowserCommand::OpenWindow {
                id: window_id,
                profile_id,
                workspace_id,
            })
            .unwrap();
    }
    state
        .dispatch(BrowserCommand::OpenTab {
            id: tab_id,
            window_id: first_window,
        })
        .unwrap();

    assert_eq!(
        state.dispatch(BrowserCommand::ActivateTab {
            window_id: second_window,
            tab_id,
        }),
        Err(BrowserError::TabNotInWindow)
    );
    assert_eq!(state.window(second_window).unwrap().active_tab(), None);
}

#[test]
fn duplicate_ids_and_empty_names_are_rejected_without_state_changes() {
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    assert_eq!(
        state.dispatch(BrowserCommand::CreateProfile {
            id: profile_id,
            name: "Another".into(),
        }),
        Err(BrowserError::DuplicateProfileId)
    );
    assert_eq!(
        state.dispatch(BrowserCommand::CreateProfile {
            id: ProfileId::new(2).unwrap(),
            name: "  ".into(),
        }),
        Err(BrowserError::EmptyName)
    );
    assert_eq!(state.profiles().count(), 1);
}

#[test]
fn failed_commands_preserve_all_domain_state() {
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let workspace_id = workspace(&mut state, profile_id);
    let window_id = WindowId::new(1).unwrap();
    let tab_id = TabId::new(1).unwrap();
    state
        .dispatch(BrowserCommand::OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        })
        .unwrap();
    state
        .dispatch(BrowserCommand::OpenTab {
            id: tab_id,
            window_id,
        })
        .unwrap();

    let invalid_commands = [
        BrowserCommand::CreateWorkspace {
            id: WorkspaceId::new(2).unwrap(),
            profile_id: ProfileId::new(99).unwrap(),
            name: "Missing profile".into(),
        },
        BrowserCommand::OpenWindow {
            id: WindowId::new(2).unwrap(),
            profile_id,
            workspace_id: WorkspaceId::new(99).unwrap(),
        },
        BrowserCommand::OpenTab {
            id: TabId::new(2).unwrap(),
            window_id: WindowId::new(99).unwrap(),
        },
        BrowserCommand::CloseTab {
            window_id,
            tab_id: TabId::new(99).unwrap(),
        },
        BrowserCommand::ActivateTab {
            window_id: WindowId::new(99).unwrap(),
            tab_id,
        },
    ];

    for command in invalid_commands {
        let before = state.clone();
        assert!(state.dispatch(command).is_err());
        assert_eq!(state, before, "failed command changed domain state");
    }
}

#[test]
fn view_registry_rejects_stale_navigation_and_reused_view_ids() {
    use browser_domain::registry::{Registry, RegistryError, ViewId};
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let workspace_id = workspace(&mut state, profile_id);
    let window_id = WindowId::new(1).unwrap();
    state
        .dispatch(BrowserCommand::OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        })
        .unwrap();
    let id = TabId::new(1).unwrap();
    let other = TabId::new(2).unwrap();
    for tab in [id, other] {
        state
            .dispatch(BrowserCommand::OpenTab { id: tab, window_id })
            .unwrap();
    }
    let mut registry = Registry::default();
    let view = ViewId::new(1).unwrap();
    assert_eq!(
        registry.bind(&state, WindowId::new(2).unwrap(), id, view),
        Err(RegistryError::WrongOwner)
    );
    let first = registry.bind(&state, window_id, id, view).unwrap();
    assert_eq!(
        registry.bind(&state, window_id, other, view),
        Err(RegistryError::Occupied)
    );
    let old = registry.navigate(first).unwrap();
    let latest = registry.navigate(first).unwrap();
    assert!(!registry.complete(old));
    assert!(registry.complete(latest));
    assert!(!registry.complete(latest));
    let pending = registry.navigate(first).unwrap();
    assert!(registry.detach(first));
    let second = registry.bind(&state, window_id, other, view).unwrap();
    assert!(!registry.detach(first));
    assert!(!registry.complete(pending));
    assert_eq!(registry.navigate(first), Err(RegistryError::Stale));
    assert_eq!(registry.lookup(view), Some(second));
    assert_eq!(second.tab(), other);
}

#[test]
fn engine_loss_invalidates_all_bindings_and_pending_requests() {
    use browser_domain::registry::{Registry, RegistryError, ViewId};

    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let workspace_id = workspace(&mut state, profile_id);
    let window_id = WindowId::new(1).unwrap();
    state
        .dispatch(BrowserCommand::OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        })
        .unwrap();
    let [first_tab, second_tab] = [TabId::new(1).unwrap(), TabId::new(2).unwrap()];
    for tab in [first_tab, second_tab] {
        state
            .dispatch(BrowserCommand::OpenTab { id: tab, window_id })
            .unwrap();
    }
    let [first_view, second_view] = [ViewId::new(1).unwrap(), ViewId::new(2).unwrap()];
    let mut registry = Registry::default();
    let first = registry
        .bind(&state, window_id, first_tab, first_view)
        .unwrap();
    let second = registry
        .bind(&state, window_id, second_tab, second_view)
        .unwrap();
    let first_request = registry.navigate(first).unwrap();
    let second_request = registry.navigate(second).unwrap();

    let failed_epoch = registry.engine_epoch();
    assert_eq!(registry.invalidate_engine(failed_epoch), Ok(true));
    assert_eq!(registry.invalidate_engine(failed_epoch), Ok(false));
    assert_eq!(registry.for_tab(first_tab), None);
    assert_eq!(registry.for_tab(second_tab), None);
    assert_eq!(registry.lookup(first_view), None);
    assert_eq!(registry.lookup(second_view), None);
    assert!(!registry.complete(first_request));
    assert!(!registry.complete(second_request));

    let replacement = registry
        .bind(&state, window_id, first_tab, first_view)
        .unwrap();
    let new_request = registry.navigate(replacement).unwrap();
    assert_eq!(registry.invalidate_engine(failed_epoch), Ok(false));
    assert_eq!(registry.lookup(first_view), Some(replacement));
    assert_ne!(replacement, first);
    assert_ne!(new_request, first_request);
    assert_eq!(registry.navigate(first), Err(RegistryError::Stale));
    assert!(!registry.detach(first));
    assert!(!registry.complete(first_request));
    assert!(registry.complete(new_request));
}

#[test]
fn renaming_a_workspace_replays_without_changing_window_or_tab_selection() {
    let mut state = BrowserState::default();
    let profile_id = profile(&mut state);
    let id = workspace(&mut state, profile_id);
    let window_id = WindowId::new(1).unwrap();
    state
        .dispatch(BrowserCommand::OpenWindow {
            id: window_id,
            profile_id,
            workspace_id: id,
        })
        .unwrap();
    state
        .dispatch(BrowserCommand::CreateTab { window_id })
        .unwrap();
    let other = WorkspaceId::new(2).unwrap();
    state
        .dispatch(BrowserCommand::CreateWorkspace {
            id: other,
            profile_id,
            name: "Personal".into(),
        })
        .unwrap();
    let before = state.window(window_id).unwrap().clone();
    let mut replay = state.clone();
    let name = "  Project notes\u{2003}";
    let events = state
        .dispatch(BrowserCommand::RenameWorkspace {
            id,
            profile_id,
            name: name.into(),
        })
        .unwrap();
    assert_eq!(
        events,
        vec![browser_domain::BrowserEvent::WorkspaceRenamed {
            id,
            profile_id,
            name: name.into(),
        }]
    );
    for event in events {
        replay.reduce(event).unwrap();
    }
    assert_eq!(state, replay);
    let renamed = state.workspace(id).unwrap();
    assert_eq!(renamed.name(), "Project notes");
    assert_eq!(renamed.profile_id(), profile_id);
    assert_eq!(state.workspace(other).unwrap().name(), "Personal");
    assert_eq!(state.window(window_id), Some(&before));
}

#[test]
fn invalid_workspace_renames_are_atomic_on_dispatch_and_replay() {
    use BrowserError::{EmptyName, ProfileNotFound, WorkspaceNotFound, WorkspaceProfileMismatch};

    let mut state = BrowserState::default();
    let owner = profile(&mut state);
    let target = workspace(&mut state, owner);
    let other = ProfileId::new(2).unwrap();
    state
        .dispatch(BrowserCommand::CreateProfile {
            id: other,
            name: "Work".into(),
        })
        .unwrap();
    let before = state.clone();

    for (id, profile_id, name, error) in [
        (target, owner, "\t\u{2003} ", EmptyName),
        (target, other, "Notes", WorkspaceProfileMismatch),
        (target, ProfileId::new(3).unwrap(), "Notes", ProfileNotFound),
        (
            WorkspaceId::new(2).unwrap(),
            owner,
            "Notes",
            WorkspaceNotFound,
        ),
    ] {
        assert_eq!(
            state.dispatch(BrowserCommand::RenameWorkspace {
                id,
                profile_id,
                name: name.into()
            }),
            Err(error)
        );
        assert_eq!(state, before);
        assert_eq!(
            state.reduce(browser_domain::BrowserEvent::WorkspaceRenamed {
                id,
                profile_id,
                name: name.into()
            }),
            Err(error)
        );
        assert_eq!(state, before);
    }
}
