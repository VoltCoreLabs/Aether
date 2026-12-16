use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{Binding, Registry, RegistryError, ViewId},
};

/// Each supervisor starts with the same local tab, view and sequence numbers.
fn bound_registry() -> (Registry, Binding) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let window_id = WindowId::new(1).unwrap();
    let tab = TabId::new(1).unwrap();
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
        BrowserCommand::OpenTab { id: tab, window_id },
    ] {
        state.dispatch(command).unwrap();
    }

    let mut registry = Registry::default();
    let binding = registry
        .bind(&state, window_id, tab, ViewId::new(1).unwrap())
        .unwrap();
    (registry, binding)
}

#[test]
fn foreign_binding_cannot_navigate_or_detach_the_local_view() {
    let (_, foreign) = bound_registry();
    let (mut registry, local) = bound_registry();
    let pending = registry.navigate(local).unwrap();

    assert_eq!(registry.navigate(foreign), Err(RegistryError::Stale));
    assert!(!registry.detach(foreign));
    assert_eq!(registry.lookup(local.view()), Some(local));
    assert!(registry.complete(pending));
}

#[test]
fn foreign_completion_cannot_consume_a_matching_navigation() {
    let (mut first, first_view) = bound_registry();
    let (mut second, second_view) = bound_registry();
    let a = first.navigate(first_view).unwrap();
    let b = second.navigate(second_view).unwrap();

    assert_eq!(a.id(), b.id());
    assert!(!second.complete(a));
    assert!(second.complete(b));
    assert!(first.complete(a));
}

#[test]
fn foreign_exit_cannot_clear_a_live_engine_or_its_replacement() {
    let (mut first, first_view) = bound_registry();
    let (mut second, local) = bound_registry();
    let foreign_epoch = first.engine_epoch();
    let local_epoch = second.engine_epoch();
    let pending = second.navigate(local).unwrap();

    assert_eq!(second.invalidate_engine(foreign_epoch), Ok(false));
    assert_eq!(second.engine_epoch(), local_epoch);
    assert_eq!(second.for_tab(local.tab()), Some(local));
    assert!(second.complete(pending));

    // Advance both sequences equally; their replacement epochs must also differ.
    first.navigate(first_view).unwrap();
    assert_eq!(first.invalidate_engine(foreign_epoch), Ok(true));
    assert_eq!(second.invalidate_engine(local_epoch), Ok(true));
    assert_eq!(second.invalidate_engine(first.engine_epoch()), Ok(false));
}
