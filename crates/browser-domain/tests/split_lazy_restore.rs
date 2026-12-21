use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        RestoreClosedTab, SetSplit,
    },
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{Binding, Registry, RegistryError::Stale, ViewId},
    session::{LazyBindingRequest, ProfileLayout},
    split::{Axis, Split},
};

fn profile() -> ProfileId {
    ProfileId::new(1).unwrap()
}

fn space() -> WorkspaceId {
    WorkspaceId::new(1).unwrap()
}

fn window() -> WindowId {
    WindowId::new(1).unwrap()
}

fn tab(id: u64) -> TabId {
    TabId::new(id).unwrap()
}

fn view(id: u64) -> ViewId {
    ViewId::new(id).unwrap()
}

fn registered() -> BrowserState {
    let mut state = BrowserState::default();
    for command in [
        CreateProfile {
            id: profile(),
            name: "Profile".into(),
        },
        CreateWorkspace {
            id: space(),
            profile_id: profile(),
            name: "Space".into(),
        },
    ] {
        state.dispatch(command).unwrap();
    }
    state
}

fn restored(active: TabId) -> (BrowserState, ProfileLayout, Split) {
    let mut source = registered();
    source
        .dispatch(OpenWindow {
            id: window(),
            profile_id: profile(),
            workspace_id: space(),
        })
        .unwrap();
    for id in (1..=3).map(tab) {
        source
            .dispatch(OpenTab {
                id,
                window_id: window(),
            })
            .unwrap();
    }
    let split = Split::new([tab(1), tab(2)], Axis::Vertical, 40).unwrap();
    source
        .dispatch(SetSplit {
            window_id: window(),
            split: Some(split),
        })
        .unwrap();
    source
        .dispatch(ActivateTab {
            window_id: window(),
            tab_id: active,
        })
        .unwrap();

    let saved = source.profile_layout(profile()).unwrap();
    let mut state = registered();
    state.restore_profile_snapshot(profile(), &saved).unwrap();
    assert_eq!(state.profile_layout(profile()).unwrap(), saved);
    (state, saved, split)
}

fn prepare_peer(
    state: &BrowserState,
    saved: &ProfileLayout,
) -> (Registry, Binding, LazyBindingRequest) {
    let mut registry = Registry::default();
    let active = registry.bind(state, window(), tab(2), view(1)).unwrap();
    let pending = saved
        .begin_lazy_binding(state, &mut registry, (window(), tab(1)))
        .unwrap();
    (registry, active, pending)
}

#[test]
fn the_active_pane_binds_first_even_when_it_is_second_in_display_order() {
    let (state, saved, _) = restored(tab(2));
    let mut registry = Registry::default();
    let active = (window(), tab(2));
    let peer = (window(), tab(1));
    let hidden = (window(), tab(3));
    assert!(saved.active_tabs().eq([active]));
    assert!(saved.lazy_candidates(&state, &registry).eq([active]));
    let active_request = saved
        .begin_lazy_binding(&state, &mut registry, active)
        .unwrap();
    assert!(matches!(
        saved.begin_lazy_binding(&state, &mut registry, peer),
        Err(Stale)
    ));
    assert!(matches!(
        saved.begin_lazy_binding(&state, &mut registry, hidden),
        Err(Stale)
    ));
    let first = saved
        .bind_lazy_candidate(&state, &mut registry, &active_request, view(1))
        .unwrap();

    assert!(saved.lazy_candidates(&state, &registry).eq([peer]));
    assert!(matches!(
        saved.begin_lazy_binding(&state, &mut registry, hidden),
        Err(Stale)
    ));
    let superseded = saved
        .begin_lazy_binding(&state, &mut registry, peer)
        .unwrap();
    let latest = saved
        .begin_lazy_binding(&state, &mut registry, peer)
        .unwrap();
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &superseded, view(2)),
        Err(Stale)
    );
    assert_eq!(registry.for_tab(tab(1)), None);
    let second = saved
        .bind_lazy_candidate(&state, &mut registry, &latest, view(2))
        .unwrap();

    assert_eq!(registry.visible_binding(&state, window(), 0), Some(second));
    assert_eq!(registry.visible_binding(&state, window(), 1), Some(first));
    assert_eq!(state.window(window()).unwrap().active_tab(), Some(tab(2)));
    assert_eq!(registry.for_tab(tab(3)), None);
    assert!(saved.lazy_candidates(&state, &registry).next().is_none());
    assert!(registry.detach(second));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &latest, view(2)),
        Err(Stale)
    );
}

#[test]
fn a_saved_hidden_pair_cannot_follow_the_selected_third_tab() {
    let (state, saved, pair) = restored(tab(3));
    let mut registry = Registry::default();
    assert_eq!(state.window(window()).unwrap().split(), Some(pair));
    assert!(
        saved
            .lazy_candidates(&state, &registry)
            .eq([(window(), tab(3))])
    );
    let selected = saved
        .begin_lazy_binding(&state, &mut registry, (window(), tab(3)))
        .unwrap();
    saved
        .bind_lazy_candidate(&state, &mut registry, &selected, view(1))
        .unwrap();
    assert!(saved.lazy_candidates(&state, &registry).next().is_none());
    for id in pair.tabs() {
        assert!(matches!(
            saved.begin_lazy_binding(&state, &mut registry, (window(), id)),
            Err(Stale)
        ));
        assert_eq!(registry.for_tab(id), None);
    }
}

#[test]
fn layout_changes_or_closed_tabs_do_not_apply_a_prepared_peer() {
    let (state, saved, pair) = restored(tab(2));
    for change in [
        SetSplit {
            window_id: window(),
            split: Some(pair.swapped()),
        },
        SetSplit {
            window_id: window(),
            split: pair.resized(60),
        },
        SetSplit {
            window_id: window(),
            split: None,
        },
        ActivateTab {
            window_id: window(),
            tab_id: tab(3),
        },
        CloseTab {
            window_id: window(),
            tab_id: tab(1),
        },
        CloseTab {
            window_id: window(),
            tab_id: tab(2),
        },
    ] {
        let mut changed = state.clone();
        let (mut registry, first, pending) = prepare_peer(&changed, &saved);
        changed.dispatch(change).unwrap();
        assert_eq!(
            saved.bind_lazy_candidate(&changed, &mut registry, &pending, view(2)),
            Err(Stale)
        );
        let current = changed.profile_layout(profile()).unwrap();
        assert_eq!(
            current.bind_lazy_candidate(&changed, &mut registry, &pending, view(2)),
            Err(Stale)
        );
        assert_eq!(registry.for_tab(tab(2)), Some(first));
        assert_eq!(registry.lookup(view(2)), None);
    }
}

#[test]
fn a_reopened_primary_or_peer_has_a_different_opening_even_with_the_same_ids() {
    for id in [tab(1), tab(2)] {
        let (mut state, saved, split) = restored(tab(2));
        let (mut registry, first, pending) = prepare_peer(&state, &saved);
        for command in [
            CloseTab {
                window_id: window(),
                tab_id: id,
            },
            RestoreClosedTab {
                window_id: window(),
                tab_id: id,
            },
            SetSplit {
                window_id: window(),
                split: Some(split),
            },
            ActivateTab {
                window_id: window(),
                tab_id: tab(2),
            },
        ] {
            state.dispatch(command).unwrap();
        }
        let visible = state.window(window()).unwrap().visible_layout().unwrap();
        assert_eq!(visible.split(), Some(split));
        assert_eq!(visible.focused_tab(), tab(2));
        assert_eq!(registry.for_tab(tab(2)), Some(first));
        assert_eq!(
            saved.bind_lazy_candidate(&state, &mut registry, &pending, view(2)),
            Err(Stale)
        );
        assert_eq!(registry.lookup(view(2)), None);
    }
}

#[test]
fn primary_rebinding_and_engine_exit_invalidate_the_pending_peer_even_on_id_reuse() {
    let (state, saved, _) = restored(tab(2));
    let (mut registry, first, pending) = prepare_peer(&state, &saved);
    assert!(registry.detach(first));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &pending, view(2)),
        Err(Stale)
    );
    let replacement = registry
        .bind(&state, window(), first.tab(), first.view())
        .unwrap();
    assert_ne!(replacement, first);
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &pending, view(2)),
        Err(Stale)
    );
    assert_eq!(registry.for_tab(tab(2)), Some(replacement));
    assert_eq!(registry.lookup(view(2)), None);

    let latest = saved
        .begin_lazy_binding(&state, &mut registry, (window(), tab(1)))
        .unwrap();
    assert_eq!(
        registry.invalidate_engine(registry.engine_epoch()),
        Ok(true)
    );
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &latest, view(2)),
        Err(Stale)
    );
    assert_eq!(registry.lookup(view(2)), None);
    assert!(
        saved
            .lazy_candidates(&state, &registry)
            .eq([(window(), tab(2))])
    );
}

#[test]
fn fresh_lazy_peer_waits_for_the_reopened_primary_binding() {
    let (mut state, saved, split) = restored(tab(2));
    let active = (window(), tab(2));
    let peer = (window(), tab(1));
    let mut registry = Registry::default();
    let old = registry.bind(&state, active.0, active.1, view(1)).unwrap();
    // A transactional clone still has the same opening.
    assert_eq!(
        registry.visible_binding(&state.clone(), window(), 1),
        Some(old)
    );
    assert!(saved.lazy_candidates(&state, &registry).eq([peer]));

    for command in [
        CloseTab {
            window_id: active.0,
            tab_id: active.1,
        },
        RestoreClosedTab {
            window_id: active.0,
            tab_id: active.1,
        },
        SetSplit {
            window_id: active.0,
            split: Some(split),
        },
        ActivateTab {
            window_id: active.0,
            tab_id: active.1,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    let visible = state.window(window()).unwrap().visible_layout().unwrap();
    assert_eq!(visible.split(), Some(split));
    assert_eq!(visible.focused_tab(), active.1);
    // Keep ownership of the physical binding until the host detaches it.
    assert_eq!(registry.for_tab(active.1), Some(old));
    assert_eq!(registry.lookup(view(1)), Some(old));
    // But that retained binding is not live for the new model opening.
    assert_eq!(registry.visible_binding(&state, window(), 1), None);
    assert!(saved.lazy_candidates(&state, &registry).next().is_none());
    assert!(matches!(
        saved.begin_lazy_binding(&state, &mut registry, peer),
        Err(Stale)
    ));

    assert!(registry.detach(old));
    assert!(saved.lazy_candidates(&state, &registry).eq([active]));
    let request = saved
        .begin_lazy_binding(&state, &mut registry, active)
        .unwrap();
    let current = saved
        .bind_lazy_candidate(&state, &mut registry, &request, view(1))
        .unwrap();
    assert_ne!(current, old);
    assert_eq!(registry.visible_binding(&state, window(), 1), Some(current));
    assert!(saved.lazy_candidates(&state, &registry).eq([peer]));
    let request = saved
        .begin_lazy_binding(&state, &mut registry, peer)
        .unwrap();
    let peer_binding = saved
        .bind_lazy_candidate(&state, &mut registry, &request, view(2))
        .unwrap();
    assert_eq!(
        registry.visible_binding(&state, window(), 0),
        Some(peer_binding)
    );
}
