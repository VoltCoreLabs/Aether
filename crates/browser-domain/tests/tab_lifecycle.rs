use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{Registry, RegistryError, ViewId},
};

fn open_tabs(tabs: &[TabId]) -> (BrowserState, WindowId) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let window_id = WindowId::new(1).unwrap();
    for command in [
        BrowserCommand::CreateProfile {
            id: profile_id,
            name: "Default".into(),
        },
        BrowserCommand::CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Personal".into(),
        },
        BrowserCommand::OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    for &id in tabs {
        state
            .dispatch(BrowserCommand::OpenTab { id, window_id })
            .unwrap();
    }
    (state, window_id)
}

#[test]
fn closing_during_load_preserves_mru_load_and_rejects_late_completion() {
    let fallback = TabId::new(1).unwrap();
    let background = TabId::new(2).unwrap();
    let tab_id = TabId::new(3).unwrap();
    let (mut state, window_id) = open_tabs(&[fallback, background, tab_id]);
    // After closing the active tab, MRU should win over strip order.
    for tab_id in [fallback, tab_id] {
        state
            .dispatch(BrowserCommand::ActivateTab { window_id, tab_id })
            .unwrap();
    }

    let mut registry = Registry::default();
    let other = registry
        .bind(&state, window_id, fallback, ViewId::new(1).unwrap())
        .unwrap();
    let view = ViewId::new(2).unwrap();
    let closing = registry.bind(&state, window_id, tab_id, view).unwrap();
    let other_load = registry.navigate(other).unwrap();
    let stale_load = registry.navigate(closing).unwrap();

    // A discarded view requires an explicit detach, unlike a hidden view.
    state
        .dispatch(BrowserCommand::CloseTab { window_id, tab_id })
        .unwrap();
    assert!(registry.detach(closing));
    assert_eq!(
        state.window(window_id).unwrap().active_tab(),
        Some(fallback)
    );
    assert!(registry.complete(other_load));

    state
        .dispatch(BrowserCommand::RestoreClosedTab { window_id, tab_id })
        .unwrap();
    assert_eq!(state.window(window_id).unwrap().active_tab(), Some(tab_id));
    let restored = registry.bind(&state, window_id, tab_id, view).unwrap();
    let current = registry.navigate(restored).unwrap();
    assert!(!registry.complete(stale_load));
    assert!(!registry.detach(closing));
    assert!(registry.complete(current));
}

#[test]
fn engine_loss_while_hidden_requires_restore_before_rebinding_the_last_tab() {
    let tab_id = TabId::new(1).unwrap();
    let (mut state, window_id) = open_tabs(&[tab_id]);
    let mut registry = Registry::default();
    let view = ViewId::new(1).unwrap();
    let epoch = registry.engine_epoch();
    let retained = registry.bind(&state, window_id, tab_id, view).unwrap();
    let pending = registry.navigate(retained).unwrap();

    // Retain the hidden view until the engine stops.
    state
        .dispatch(BrowserCommand::CloseTab { window_id, tab_id })
        .unwrap();
    assert_eq!(state.window(window_id).unwrap().active_tab(), None);
    assert_eq!(registry.invalidate_engine(epoch), Ok(true));
    assert!(!registry.complete(pending));
    assert_eq!(
        registry.bind(&state, window_id, tab_id, view),
        Err(RegistryError::UnknownTab)
    );

    state
        .dispatch(BrowserCommand::RestoreClosedTab { window_id, tab_id })
        .unwrap();
    let replacement = registry.bind(&state, window_id, tab_id, view).unwrap();
    let current = registry.navigate(replacement).unwrap();
    assert!(registry.complete(current));
}
