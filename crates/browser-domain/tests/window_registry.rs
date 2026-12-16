use browser_domain::{
    BrowserCommand::{CloseTab, CloseWindow, CreateProfile, CreateWorkspace, OpenTab, OpenWindow},
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    presentation::Presentation,
    registry::{Registry, RegistryError, ViewId},
};
use std::num::NonZeroU64;

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn view(n: u64) -> ViewId {
    ViewId::new(n).unwrap()
}

fn setup() -> (BrowserState, WindowId, WindowId) {
    let mut state = BrowserState::default();
    let [first, second] = [1, 2].map(|n| WindowId::new(n).unwrap());
    for id in [first, second] {
        let profile_id = ProfileId::new(id.get()).unwrap();
        let workspace_id = WorkspaceId::new(id.get()).unwrap();
        for command in [
            CreateProfile {
                id: profile_id,
                name: "Profile".into(),
            },
            CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Space".into(),
            },
            OpenWindow {
                id,
                profile_id,
                workspace_id,
            },
        ] {
            state.dispatch(command).unwrap();
        }
    }
    for (n, window_id) in [(1, first), (2, first), (3, second)] {
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id,
            })
            .unwrap();
    }
    (state, first, second)
}

#[test]
fn closing_one_window_retires_its_open_and_retained_bindings_only() {
    let (mut state, first, second) = setup();
    let mut registry = Registry::default();
    let hidden = registry.bind(&state, first, tab(1), view(1)).unwrap();
    let active = registry.bind(&state, first, tab(2), view(2)).unwrap();
    let other = registry.bind(&state, second, tab(3), view(3)).unwrap();
    let requests = [hidden, active, other].map(|binding| registry.navigate(binding).unwrap());
    let mut display = Presentation::default();
    let frame = display
        .activate(&registry, active)
        .unwrap()
        .stamp(NonZeroU64::MIN);

    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: tab(1),
        })
        .unwrap();
    let mut replay = state.clone();
    for event in state.dispatch(CloseWindow { window_id: first }).unwrap() {
        replay.reduce(event).unwrap();
    }
    assert_eq!(
        registry.detach_closed_window(&state, first),
        Ok(vec![hidden, active])
    );
    assert_eq!(state, replay);
    assert!(!display.accept(&registry, &frame));
    for request in &requests[..2] {
        assert_eq!(registry.lookup(request.binding().view()), None);
        assert_eq!(registry.for_tab(request.binding().tab()), None);
        assert!(!registry.complete(*request));
    }
    assert_eq!(registry.lookup(other.view()), Some(other));
    assert!(registry.complete(requests[2]));

    // A repeat notification must not detach a view reassigned to another window.
    state
        .dispatch(OpenTab {
            id: tab(1),
            window_id: second,
        })
        .unwrap();
    let replacement = registry.bind(&state, second, tab(1), view(1)).unwrap();
    let pending = registry.navigate(replacement).unwrap();
    assert_eq!(registry.detach_closed_window(&state, first), Ok(vec![]));
    assert_eq!(registry.lookup(view(1)), Some(replacement));
    assert!(registry.complete(pending));
}

#[test]
fn the_host_can_retire_each_engine_independently_even_after_history_eviction() {
    let (mut state, first, _) = setup();
    let mut left = Registry::default();
    let mut right = Registry::default();
    let old = left.bind(&state, first, tab(1), view(1)).unwrap();
    let live = right.bind(&state, first, tab(2), view(1)).unwrap();
    let pending = right.navigate(live).unwrap();
    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: tab(1),
        })
        .unwrap();
    for n in 10..30 {
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id: first,
            })
            .unwrap();
        state
            .dispatch(CloseTab {
                window_id: first,
                tab_id: tab(n),
            })
            .unwrap();
    }
    assert!(
        !state
            .window(first)
            .unwrap()
            .recently_closed()
            .contains(&tab(1))
    );
    state.dispatch(CloseWindow { window_id: first }).unwrap();

    assert_eq!(left.detach_closed_window(&state, first), Ok(vec![old]));
    assert_eq!(right.lookup(view(1)), Some(live));
    assert!(right.is_pending(pending));
    assert_eq!(right.detach_closed_window(&state, first), Ok(vec![live]));
    assert!(!right.complete(pending));
}

#[test]
fn open_and_unknown_windows_cannot_discard_a_live_binding() {
    let (state, first, _) = setup();
    let mut registry = Registry::default();
    let binding = registry.bind(&state, first, tab(1), view(1)).unwrap();
    let pending = registry.navigate(binding).unwrap();
    for id in [first, WindowId::new(9).unwrap()] {
        assert_eq!(
            registry.detach_closed_window(&state, id),
            Err(RegistryError::Stale)
        );
        assert_eq!(registry.lookup(view(1)), Some(binding));
        assert!(registry.is_pending(pending));
    }
    assert!(registry.complete(pending));
}

#[test]
fn closing_a_window_without_views_retires_only_its_pending_opening() {
    let (mut state, first, second) = setup();
    let mut registry = Registry::default();
    let first_layout = state.profile_layout(ProfileId::new(1).unwrap()).unwrap();
    let second_layout = state.profile_layout(ProfileId::new(2).unwrap()).unwrap();
    let pending = first_layout
        .begin_lazy_binding(&state, &mut registry, (first, tab(2)))
        .unwrap();
    let other = second_layout
        .begin_lazy_binding(&state, &mut registry, (second, tab(3)))
        .unwrap();

    let selection_at_start = state.clone();
    state.dispatch(CloseWindow { window_id: first }).unwrap();
    for _ in 0..2 {
        assert_eq!(registry.detach_closed_window(&state, first), Ok(vec![]));
    }
    // Even the immutable selection from the start of preparation no longer
    // suffices: the registry itself has retired this request.
    assert_eq!(
        first_layout.bind_lazy_candidate(&selection_at_start, &mut registry, &pending, view(1)),
        Err(RegistryError::Stale)
    );
    assert!(registry.lookup(view(1)).is_none());
    let bound = second_layout
        .bind_lazy_candidate(&state, &mut registry, &other, view(1))
        .unwrap();
    assert_eq!(bound.tab(), tab(3));
    assert_eq!(registry.for_tab(tab(3)), Some(bound));
}

#[test]
fn rejected_window_cleanup_preserves_a_pending_opening() {
    let (state, first, _) = setup();
    let mut registry = Registry::default();
    let layout = state.profile_layout(ProfileId::new(1).unwrap()).unwrap();
    let pending = layout
        .begin_lazy_binding(&state, &mut registry, (first, tab(2)))
        .unwrap();
    for id in [first, WindowId::new(42).unwrap()] {
        assert_eq!(
            registry.detach_closed_window(&state, id),
            Err(RegistryError::Stale)
        );
    }
    let bound = layout
        .bind_lazy_candidate(&state, &mut registry, &pending, view(2))
        .unwrap();
    assert_eq!(bound.tab(), tab(2));
    assert_eq!(registry.lookup(view(2)), Some(bound));
}
