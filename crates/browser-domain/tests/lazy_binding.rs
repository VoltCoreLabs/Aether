use browser_domain::{
    BrowserCommand::{
        CloseTab, CreateProfile, CreateWorkspace, ReportWindowFocus, RestoreClosedTab,
    },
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
    let view = ViewId::new(1).unwrap();
    let initial = saved.lazy_candidates(&state, &registry).next().unwrap();
    assert_eq!(initial, (window, tab(100)));
    let first = saved
        .begin_lazy_binding(&state, &mut registry, initial)
        .unwrap();

    let mut cycle = TabCycle::start(&state).unwrap();
    assert_eq!(cycle.forward(), tab(99));
    assert!(saved.lazy_candidates(&state, &registry).eq([initial]));
    assert!((1..=100).all(|n| registry.for_tab(tab(n)).is_none()));
    state.dispatch(cycle.finish(&state).unwrap()).unwrap();

    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &first, view),
        Err(Stale)
    );
    let candidate = (window, tab(99));
    assert!(matches!(
        saved.begin_lazy_binding(&state, &mut registry, candidate),
        Err(Stale)
    ));
    assert_eq!(registry.lookup(view), None);

    let latest = state.profile_layout(saved.profile_id()).unwrap();
    let current = latest
        .begin_lazy_binding(&state, &mut registry, candidate)
        .unwrap();
    let bound = latest
        .bind_lazy_candidate(&state, &mut registry, &current, view)
        .unwrap();
    let pending = registry.navigate(bound).unwrap();
    assert!(matches!(
        latest.begin_lazy_binding(&state, &mut registry, candidate),
        Err(Occupied)
    ));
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
fn only_the_latest_request_for_this_opening_can_bind_once() {
    let (mut state, saved, window_id) = restored(1, 1);
    let mut registry = Registry::default();
    let view = ViewId::new(1).unwrap();
    let tab_id = tab(100);
    let pair = (window_id, tab_id);
    let original = saved
        .begin_lazy_binding(&state, &mut registry, pair)
        .unwrap();
    state.dispatch(CloseTab { window_id, tab_id }).unwrap();
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &original, view),
        Err(Stale)
    );
    state
        .dispatch(RestoreClosedTab { window_id, tab_id })
        .unwrap();
    // Same visible IDs, but a different opening, even before a new request.
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &original, view),
        Err(Stale)
    );
    assert_eq!(registry.lookup(view), None);

    let superseded = saved
        .begin_lazy_binding(&state, &mut registry, pair)
        .unwrap();
    let current = saved
        .begin_lazy_binding(&state, &mut registry, pair)
        .unwrap();
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &superseded, view),
        Err(Stale)
    );
    let binding = saved
        .bind_lazy_candidate(&state, &mut registry, &current, view)
        .unwrap();
    assert!(registry.detach(binding));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &current, view),
        Err(Stale)
    );
    assert_eq!(registry.lookup(view), None);
    assert_eq!(registry.for_tab(tab_id), None);
}

#[test]
fn a_reassigned_selection_and_a_replaced_or_foreign_engine_are_stale() {
    let (state, saved, window) = restored(1, 1);
    let mut registry = Registry::default();
    let epoch = registry.engine_epoch();
    let view = ViewId::new(9).unwrap();
    let candidate = (window, tab(100));
    let request = saved
        .begin_lazy_binding(&state, &mut registry, candidate)
        .unwrap();
    for (profile, workspace) in [(2, 1), (1, 2)] {
        let (other, _, _) = restored(profile, workspace);
        assert_eq!(
            saved.bind_lazy_candidate(&other, &mut registry, &request, view),
            Err(Stale)
        );
    }
    let absent = (WindowId::new(9).unwrap(), candidate.1);
    assert!(matches!(
        saved.begin_lazy_binding(&state, &mut registry, absent),
        Err(Stale)
    ));
    assert_eq!(
        saved.bind_lazy_candidate(&BrowserState::default(), &mut registry, &request, view),
        Err(Stale)
    );
    let mut foreign = Registry::default();
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut foreign, &request, view),
        Err(Stale)
    );
    assert_eq!(registry.invalidate_engine(epoch), Ok(true));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &request, view),
        Err(Stale)
    );
    assert_eq!(registry.lookup(view), None);
    assert_eq!(registry.for_tab(candidate.1), None);
}

#[test]
fn a_busy_view_preserves_the_request_and_an_ordinary_binding_retires_it() {
    let (state, saved, window) = restored(1, 1);
    let mut registry = Registry::default();
    let view = ViewId::new(1).unwrap();
    let candidate = (window, tab(100));
    let request = saved
        .begin_lazy_binding(&state, &mut registry, candidate)
        .unwrap();
    let background = registry.bind(&state, window, tab(1), view).unwrap();
    let pending = registry.navigate(background).unwrap();
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &request, view),
        Err(Occupied)
    );
    assert_eq!(registry.lookup(view), Some(background));
    assert_eq!(registry.for_tab(candidate.1), None);
    assert!(registry.complete(pending));
    assert!(registry.detach(background));
    let ready = saved
        .bind_lazy_candidate(&state, &mut registry, &request, view)
        .unwrap();
    assert!(registry.detach(ready));

    let old = saved
        .begin_lazy_binding(&state, &mut registry, candidate)
        .unwrap();
    let ordinary = registry.bind(&state, window, candidate.1, view).unwrap();
    assert!(registry.detach(ordinary));
    assert_eq!(
        saved.bind_lazy_candidate(&state, &mut registry, &old, view),
        Err(Stale)
    );
}

#[test]
fn independent_windows_keep_their_own_request_when_one_is_replaced() {
    use browser_domain::BrowserCommand::{OpenTab, OpenWindow};

    let (mut state, saved, first) = restored(1, 1);
    let second = WindowId::new(2).unwrap();
    state
        .dispatch(OpenWindow {
            id: second,
            profile_id: saved.profile_id(),
            workspace_id: WorkspaceId::new(1).unwrap(),
        })
        .unwrap();
    state
        .dispatch(OpenTab {
            id: tab(102),
            window_id: second,
        })
        .unwrap();
    let snapshot = state.profile_layout(saved.profile_id()).unwrap();
    let mut registry = Registry::default();
    let a = (first, tab(100));
    let b = (second, tab(102));
    let old = snapshot
        .begin_lazy_binding(&state, &mut registry, a)
        .unwrap();
    let other = snapshot
        .begin_lazy_binding(&state, &mut registry, b)
        .unwrap();
    let latest = snapshot
        .begin_lazy_binding(&state, &mut registry, a)
        .unwrap();
    let [one, two] = [1, 2].map(|n| ViewId::new(n).unwrap());
    assert_eq!(
        snapshot.bind_lazy_candidate(&state, &mut registry, &old, one),
        Err(Stale)
    );
    assert!(matches!(
        snapshot.begin_lazy_binding(&state, &mut registry, (first, b.1)),
        Err(Stale)
    ));
    let second_binding = snapshot
        .bind_lazy_candidate(&state, &mut registry, &other, two)
        .unwrap();
    let first_binding = snapshot
        .bind_lazy_candidate(&state, &mut registry, &latest, one)
        .unwrap();
    assert_eq!(registry.for_tab(a.1), Some(first_binding));
    assert_eq!(registry.for_tab(b.1), Some(second_binding));
}
