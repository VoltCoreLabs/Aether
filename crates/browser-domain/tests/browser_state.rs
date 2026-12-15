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

    let error = state
        .dispatch(BrowserCommand::OpenWindow {
            id: WindowId::new(1).unwrap(),
            profile_id: other_profile_id,
            workspace_id,
        })
        .unwrap_err();
    assert_eq!(error, BrowserError::WorkspaceProfileMismatch);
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
    assert!(state.profiles().count() == 1);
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
