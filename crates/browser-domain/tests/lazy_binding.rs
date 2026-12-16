use browser_domain::{
    BrowserCommand::{CloseTab, CreateProfile, CreateWorkspace, ReportWindowFocus},
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{
        Registry,
        RegistryError::{Occupied, Stale},
        ViewId,
    },
    session::{ProfileLayout, WindowLayout},
    tab_cycle::TabCycle,
};

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn restored(owner: u64, space: u64) -> (BrowserState, ProfileLayout, WindowId) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(owner).unwrap();
    let workspace_id = WorkspaceId::new(space).unwrap();
    let window_id = WindowId::new(1).unwrap();
    state
        .dispatch(CreateProfile {
            id: profile_id,
            name: "Profile".into(),
        })
        .unwrap();
    state
        .dispatch(CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Space".into(),
        })
        .unwrap();
    state
        .restore_profile_layout(
            profile_id,
            &[WindowLayout {
                id: window_id,
                workspace_id,
                tabs: (1..=100).map(tab).collect(),
                active_tab: Some(tab(100)),
                tab_recency: (1..=100).rev().map(tab).collect(),
                recently_closed: vec![tab(101)],
            }],
        )
        .unwrap();
    state
        .dispatch(ReportWindowFocus {
            window_id,
            focused: true,
        })
        .unwrap();
    let snapshot = state.profile_layout(profile_id).unwrap();
    (state, snapshot, window_id)
}

#[test]
fn after_mru_confirmation_only_the_new_selection_can_finish_a_lazy_bind() {
    let (mut state, saved, window) = restored(1, 1);
    let mut registry = Registry::default();
    let epoch = registry.engine_epoch();
    let view = ViewId::new(1).unwrap();
    let initial = saved.lazy_candidates(&state, &registry).next().unwrap();
    assert_eq!(initial, (window, tab(100)));

    let mut cycle = TabCycle::start(&state).unwrap();
    assert_eq!(cycle.forward(), tab(99));
    assert!(saved.lazy_candidates(&state, &registry).eq([initial]));
    assert!((1..=100).all(|n| registry.for_tab(tab(n)).is_none()));
    state.dispatch(cycle.finish(&state).unwrap()).unwrap();

    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, epoch, initial, view),
        Err(Stale)
    );
    // A caller cannot silently substitute the new active tab into the old request.
    let candidate = (window, tab(99));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, epoch, candidate, view),
        Err(Stale)
    );
    assert_eq!(registry.lookup(view), None);

    let latest = state.profile_layout(saved.profile_id()).unwrap();
    let bound = latest
        .bind_lazy_candidate(&state, &mut registry, epoch, candidate, view)
        .unwrap();
    let pending = registry.navigate(bound).unwrap();
    assert_eq!(
        latest.bind_lazy_candidate(
            &state,
            &mut registry,
            epoch,
            candidate,
            ViewId::new(2).unwrap()
        ),
        Err(Occupied)
    );
    assert!(latest.lazy_candidates(&state, &registry).next().is_none());
    assert_eq!(registry.for_tab(tab(99)), Some(bound));
    assert!(
        (1..=100)
            .filter(|&n| n != 99)
            .all(|n| registry.for_tab(tab(n)).is_none())
    );
    assert!(registry.complete(pending));
}

#[test]
fn a_closed_or_reassigned_selection_and_a_replaced_engine_are_stale() {
    let (mut state, saved, window) = restored(1, 1);
    let mut registry = Registry::default();
    let epoch = registry.engine_epoch();
    let view = ViewId::new(9).unwrap();
    let candidate = (window, tab(100));
    for (profile, workspace) in [(2, 1), (1, 2)] {
        let (other, _, _) = restored(profile, workspace);
        assert_eq!(
            saved.bind_lazy_candidate(&other, &mut registry, epoch, candidate, view),
            Err(Stale)
        );
    }
    let absent = (WindowId::new(9).unwrap(), candidate.1);
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, epoch, absent, view),
        Err(Stale)
    );
    assert_eq!(
        saved.bind_lazy_candidate(
            &BrowserState::default(),
            &mut registry,
            epoch,
            candidate,
            view
        ),
        Err(Stale)
    );
    let foreign = Registry::default().engine_epoch();
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, foreign, candidate, view),
        Err(Stale)
    );
    assert_eq!(registry.invalidate_engine(epoch), Ok(true));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, epoch, candidate, view),
        Err(Stale)
    );
    let current = registry.engine_epoch();
    state
        .dispatch(CloseTab {
            window_id: window,
            tab_id: candidate.1,
        })
        .unwrap();
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, current, candidate, view),
        Err(Stale)
    );
    assert_eq!(registry.lookup(view), None);
    assert_eq!(registry.for_tab(candidate.1), None);
}

#[test]
fn a_busy_view_keeps_its_background_mapping_and_pending_navigation() {
    let (state, saved, window) = restored(1, 1);
    let mut registry = Registry::default();
    let epoch = registry.engine_epoch();
    let view = ViewId::new(1).unwrap();
    // Ordinary binding still supports a retained background tab.
    let background = registry.bind(&state, window, tab(1), view).unwrap();
    let pending = registry.navigate(background).unwrap();
    let candidate = (window, tab(100));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, epoch, candidate, view),
        Err(Occupied)
    );
    assert_eq!(registry.lookup(view), Some(background));
    assert_eq!(registry.for_tab(candidate.1), None);
    assert!(registry.complete(pending));
}
