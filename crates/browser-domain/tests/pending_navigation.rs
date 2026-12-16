use browser_domain::{
    BrowserCommand::{CreateProfile, CreateWorkspace, OpenTab, OpenWindow},
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{Registry, ViewId},
};

fn open_tabs() -> (BrowserState, WindowId, [TabId; 2]) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let window_id = WindowId::new(1).unwrap();
    let [first, second] = [1, 2].map(|id| TabId::new(id).unwrap());
    for command in [
        CreateProfile {
            id: profile_id,
            name: "Default".into(),
        },
        CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Work".into(),
        },
        OpenWindow {
            id: window_id,
            profile_id,
            workspace_id,
        },
        OpenTab {
            id: first,
            window_id,
        },
        OpenTab {
            id: second,
            window_id,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    (state, window_id, [first, second])
}

#[test]
fn inspection_is_repeatable_and_local_to_the_current_request() {
    let (state, window, [tab, other]) = open_tabs();
    let view = ViewId::new(1).unwrap();
    let mut registry = Registry::default();
    let mut another_registry = Registry::default();
    let binding = registry.bind(&state, window, tab, view).unwrap();
    let original = registry.navigate(binding).unwrap();
    let another_binding = another_registry.bind(&state, window, tab, view).unwrap();
    let foreign = another_registry.navigate(another_binding).unwrap();
    assert_eq!(foreign.id(), original.id());
    assert!(!registry.is_pending(foreign));
    assert!(another_registry.is_pending(foreign));

    let other_binding = registry
        .bind(&state, window, other, ViewId::new(2).unwrap())
        .unwrap();
    let parallel = registry.navigate(other_binding).unwrap();
    for _ in 0..2 {
        assert!(registry.is_pending(original));
        assert!(registry.is_pending(parallel));
    }

    let current = registry.navigate(binding).unwrap();
    assert!(!registry.is_pending(original));
    assert!(!registry.complete(original));
    assert!(registry.is_pending(current));
    assert!(registry.is_pending(parallel));

    assert!(registry.complete(current));
    assert!(!registry.is_pending(current));
    assert!(!registry.complete(current));
    assert!(registry.complete(parallel));
    assert!(!registry.is_pending(parallel));
}

#[test]
fn detached_and_retired_requests_are_not_pending_after_binding_again() {
    let (state, window, [tab, _]) = open_tabs();
    let view = ViewId::new(1).unwrap();
    let mut registry = Registry::default();
    let first = registry.bind(&state, window, tab, view).unwrap();
    let detached = registry.navigate(first).unwrap();
    assert!(registry.is_pending(detached));
    assert!(registry.detach(first));

    let second = registry.bind(&state, window, tab, view).unwrap();
    let retired = registry.navigate(second).unwrap();
    assert!(!registry.is_pending(detached));
    assert!(registry.is_pending(retired));
    let epoch = registry.engine_epoch();
    assert_eq!(registry.invalidate_engine(epoch), Ok(true));

    let rebound = registry.bind(&state, window, tab, view).unwrap();
    let current = registry.navigate(rebound).unwrap();
    assert!(!registry.is_pending(retired));
    assert!(!registry.complete(retired));
    assert!(registry.is_pending(current));
    assert!(registry.complete(current));
}
