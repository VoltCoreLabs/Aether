use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateTab, CreateWorkspace, OpenTab, OpenWindow,
    },
    BrowserError, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    session::{RestoreLayoutError, WindowLayout},
};

fn profile_id(id: u64) -> ProfileId {
    ProfileId::new(id).unwrap()
}

fn window_id(id: u64) -> WindowId {
    WindowId::new(id).unwrap()
}

fn workspace_id(id: u64) -> WorkspaceId {
    WorkspaceId::new(id).unwrap()
}

fn tab_id(id: u64) -> TabId {
    TabId::new(id).unwrap()
}

fn layout(id: u64, workspace: u64, tabs: &[u64], active_tab: Option<u64>) -> WindowLayout {
    let mut tab_recency: Vec<_> = tabs.iter().rev().copied().map(tab_id).collect();
    let active_tab = active_tab.map(tab_id);
    if let Some(active) = active_tab {
        tab_recency.retain(|&id| id != active);
        tab_recency.insert(0, active);
    }
    WindowLayout {
        id: window_id(id),
        workspace_id: workspace_id(workspace),
        tabs: tabs.iter().copied().map(tab_id).collect(),
        active_tab,
        tab_recency,
        recently_closed: Vec::new(),
    }
}

fn profiles() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        let profile_id = profile_id(n);
        state
            .dispatch(CreateProfile {
                id: profile_id,
                name: format!("Profile {n}"),
            })
            .unwrap();
        state
            .dispatch(CreateWorkspace {
                id: workspace_id(n),
                profile_id,
                name: "Work".into(),
            })
            .unwrap();
    }
    state
}

fn other_window(state: &mut BrowserState, opened: u64, closed: u64) {
    let id = window_id(9);
    state
        .dispatch(OpenWindow {
            id,
            profile_id: profile_id(2),
            workspace_id: workspace_id(2),
        })
        .unwrap();
    for n in [opened, closed] {
        state
            .dispatch(OpenTab {
                id: tab_id(n),
                window_id: id,
            })
            .unwrap();
    }
    state
        .dispatch(CloseTab {
            window_id: id,
            tab_id: tab_id(closed),
        })
        .unwrap();
}

#[test]
fn restores_strip_order_and_active_tabs_without_touching_another_profile() {
    for (closed_id, restored_id, next_id) in [(100, 27, 101), (12, 90, 91)] {
        let mut state = profiles();
        other_window(&mut state, 5, closed_id);
        let other = state.window(window_id(9)).unwrap().clone();
        let other_tab = state.tab(tab_id(5)).unwrap().clone();
        let selected = profile_id(1);
        let empty = layout(2, 1, &[], None);
        let filled = layout(1, 1, &[restored_id, 7, 21], Some(7));
        state
            .restore_profile_layout(selected, &[empty.clone(), filled.clone()])
            .unwrap();

        let snapshot = state.profile_layout(selected).unwrap();
        assert_eq!(snapshot.windows(), &[filled, empty]);
        assert!(snapshot.active_tabs().eq([(window_id(1), tab_id(7))]));
        assert_eq!(state.window(window_id(9)), Some(&other));
        assert_eq!(state.tab(tab_id(5)), Some(&other_tab));

        let mut restored = profiles();
        restored
            .restore_profile_layout(selected, snapshot.windows())
            .unwrap();
        assert_eq!(restored.profile_layout(selected).unwrap(), snapshot);

        state
            .dispatch(CreateTab {
                window_id: window_id(1),
            })
            .unwrap();
        assert_eq!(
            state.window(window_id(1)).unwrap().active_tab(),
            Some(tab_id(next_id))
        );
    }
}

#[test]
fn requires_a_registered_profile_with_no_existing_windows() {
    let mut state = profiles();
    let selected = profile_id(1);
    let initial = state.clone();
    assert_eq!(
        state.restore_profile_layout(profile_id(3), &[]),
        Err(RestoreLayoutError::Domain(BrowserError::ProfileNotFound))
    );
    state.restore_profile_layout(selected, &[]).unwrap();
    assert_eq!(state, initial);

    state
        .dispatch(OpenWindow {
            id: window_id(8),
            profile_id: selected,
            workspace_id: workspace_id(1),
        })
        .unwrap();
    let existing = state.clone();
    assert_eq!(
        state.restore_profile_layout(selected, &[layout(1, 1, &[17], Some(17))]),
        Err(RestoreLayoutError::ProfileHasWindows(selected))
    );
    assert_eq!(state, existing);
}

#[test]
fn rejects_active_tabs_that_do_not_match_their_own_window() {
    let mut state = profiles();
    let selected = profile_id(1);
    let initial = state.clone();
    let first = layout(1, 1, &[10], Some(10));
    for malformed in [
        layout(2, 1, &[11], None),
        layout(2, 1, &[], Some(11)),
        layout(2, 1, &[11], Some(10)),
        layout(2, 1, &[11], Some(77)),
    ] {
        assert_eq!(
            state.restore_profile_layout(selected, &[first.clone(), malformed]),
            Err(RestoreLayoutError::InvalidActiveTab(window_id(2)))
        );
        assert_eq!(state, initial);
    }
}

#[test]
fn later_conflicts_roll_back_all_windows_tabs_and_allocator_progress() {
    use BrowserError::{
        DuplicateTabId, DuplicateWindowId, WorkspaceNotFound, WorkspaceProfileMismatch,
    };

    let mut state = profiles();
    other_window(&mut state, 5, 6);
    let initial = state.clone();
    let first = layout(1, 1, &[900], Some(900));
    for (conflict, error) in [
        (layout(1, 1, &[], None), DuplicateWindowId),
        (layout(9, 1, &[], None), DuplicateWindowId),
        (layout(2, 1, &[900], Some(900)), DuplicateTabId),
        (layout(2, 1, &[7, 7], Some(7)), DuplicateTabId),
        (layout(2, 1, &[7, 5], Some(7)), DuplicateTabId),
        (layout(2, 1, &[7, 6], Some(7)), DuplicateTabId),
        (layout(2, 2, &[], None), WorkspaceProfileMismatch),
        (layout(2, 3, &[], None), WorkspaceNotFound),
    ] {
        assert_eq!(
            state.restore_profile_layout(profile_id(1), &[first.clone(), conflict]),
            Err(RestoreLayoutError::Domain(error))
        );
        assert_eq!(state, initial);
    }
    state
        .dispatch(CreateTab {
            window_id: window_id(9),
        })
        .unwrap();
    assert_eq!(
        state.window(window_id(9)).unwrap().active_tab(),
        Some(tab_id(7))
    );
}

#[test]
fn restored_window_falls_back_to_the_most_recent_tab_not_the_neighbor() {
    let mut source = profiles();
    let mut replay = source.clone();
    let profile_id = profile_id(1);
    let window_id = window_id(1);
    let strip = [11, 12, 13, 14].map(tab_id);
    let [a, b, c, d] = strip;
    source
        .dispatch(OpenWindow {
            id: window_id,
            profile_id,
            workspace_id: workspace_id(1),
        })
        .unwrap();
    for id in strip {
        source.dispatch(OpenTab { id, window_id }).unwrap();
    }
    for tab_id in [b, c, a] {
        source.dispatch(ActivateTab { window_id, tab_id }).unwrap();
    }

    let snapshot = source.profile_layout(profile_id).unwrap();
    replay
        .restore_profile_layout(profile_id, snapshot.windows())
        .unwrap();
    assert_eq!(snapshot.windows()[0].tab_recency, [a, c, b, d]);
    assert_eq!(replay.profile_layout(profile_id).unwrap(), snapshot);
    assert_eq!(source.window(window_id).unwrap().tabs(), strip);
    assert_eq!(replay.window(window_id).unwrap().tabs(), strip);

    for (tab_id, next) in [(a, Some(c)), (c, Some(b)), (b, Some(d)), (d, None)] {
        for state in [&mut source, &mut replay] {
            state.dispatch(CloseTab { window_id, tab_id }).unwrap();
            assert_eq!(state.window(window_id).unwrap().active_tab(), next);
        }
    }
}

#[test]
fn rejects_malformed_recency_without_applying_any_windows() {
    let mut state = profiles();
    let initial = state.clone();
    let first = layout(1, 1, &[10], Some(10));
    for raw_recency in [
        vec![11],
        vec![11, 11],
        vec![11, 10],
        vec![12, 11],
        vec![11, 12, 77],
    ] {
        let mut malformed = layout(2, 1, &[11, 12], Some(11));
        malformed.tab_recency = raw_recency.into_iter().map(tab_id).collect();
        assert_eq!(
            state.restore_profile_layout(profile_id(1), &[first.clone(), malformed]),
            Err(RestoreLayoutError::InvalidTabRecency(window_id(2)))
        );
        assert_eq!(state, initial);
    }
    let mut empty = layout(2, 1, &[], None);
    empty.tab_recency = vec![tab_id(10)];
    assert_eq!(
        state.restore_profile_layout(profile_id(1), &[first, empty]),
        Err(RestoreLayoutError::InvalidTabRecency(window_id(2)))
    );
    assert_eq!(state, initial);
}

#[test]
fn restores_closed_tab_ids_in_each_window_without_opening_them() {
    use browser_domain::BrowserCommand::RestoreClosedTab;

    let mut source = profiles();
    let mut restored = source.clone();
    let selected = profile_id(1);
    let first = window_id(1);
    let second = window_id(2);
    for window in [first, second] {
        source
            .dispatch(OpenWindow {
                id: window,
                profile_id: selected,
                workspace_id: workspace_id(1),
            })
            .unwrap();
    }
    for (window_id, n) in [(first, 1), (first, 2), (second, 90), (first, 3)] {
        let id = tab_id(n);
        source.dispatch(OpenTab { id, window_id }).unwrap();
        if n != 2 {
            source
                .dispatch(CloseTab {
                    window_id,
                    tab_id: id,
                })
                .unwrap();
        }
    }

    let snapshot = source.profile_layout(selected).unwrap();
    restored
        .restore_profile_layout(selected, snapshot.windows())
        .unwrap();
    assert_eq!(
        restored.window(first).unwrap().recently_closed(),
        &[tab_id(3), tab_id(1)]
    );
    assert_eq!(
        restored.window(second).unwrap().recently_closed(),
        &[tab_id(90)]
    );
    assert!(snapshot.active_tabs().eq([(first, tab_id(2))]));
    assert_eq!(restored, source);

    restored.dispatch(CreateTab { window_id: first }).unwrap();
    assert_eq!(
        restored.window(first).unwrap().active_tab(),
        Some(tab_id(91))
    );
    restored
        .dispatch(RestoreClosedTab {
            window_id: second,
            tab_id: tab_id(90),
        })
        .unwrap();
    assert_eq!(
        restored.window(second).unwrap().active_tab(),
        Some(tab_id(90))
    );
}

#[test]
fn rejects_conflicting_closed_ids_atomically_across_windows_and_profiles() {
    let mut state = profiles();
    other_window(&mut state, 5, 6);
    let initial = state.clone();
    let mut first = layout(1, 1, &[100], Some(100));
    first.recently_closed = vec![tab_id(101)];

    // Duplicate, same-window open, earlier window open/closed, other profile open/closed.
    for conflict in [88, 7, 100, 101, 5, 6] {
        let mut second = layout(2, 1, &[7], Some(7));
        second.recently_closed = vec![tab_id(88), tab_id(conflict)];
        assert_eq!(
            state.restore_profile_layout(profile_id(1), &[first.clone(), second]),
            Err(RestoreLayoutError::Domain(BrowserError::DuplicateTabId))
        );
        assert_eq!(state, initial);
    }
}

#[test]
fn accepts_a_full_history_but_never_silently_truncates_a_snapshot() {
    let mut state = profiles();
    let initial = state.clone();
    let mut window = layout(1, 1, &[], None);
    window.recently_closed = (1..=21).map(tab_id).collect();
    assert_eq!(
        state.restore_profile_layout(profile_id(1), &[window.clone()]),
        Err(RestoreLayoutError::TooManyClosedTabs(window.id))
    );
    assert_eq!(state, initial);

    window.recently_closed.pop();
    state
        .restore_profile_layout(profile_id(1), std::slice::from_ref(&window))
        .unwrap();
    let restored = state.window(window.id).unwrap();
    assert!(restored.tabs().is_empty());
    assert_eq!(restored.recently_closed(), window.recently_closed);
}

fn mixed_layout(count: u64) -> WindowLayout {
    let ids = (1..=count).collect::<Vec<_>>();
    let mut window = layout(1, 1, &ids, Some(1));
    window.tab_recency = window
        .tabs
        .iter()
        .step_by(2)
        .chain(window.tabs.iter().skip(1).step_by(2))
        .copied()
        .collect();
    window.recently_closed = (count + 1..=count + 20).map(tab_id).collect();
    window
}

#[test]
fn restores_a_large_mixed_activation_order_and_uses_it_for_successive_closes() {
    let mut state = profiles();
    let window = mixed_layout(100);
    state
        .restore_profile_layout(profile_id(1), std::slice::from_ref(&window))
        .unwrap();
    assert_eq!(
        state.profile_layout(profile_id(1)).unwrap().windows(),
        std::slice::from_ref(&window)
    );
    for tab_id in window.tab_recency {
        assert_eq!(state.window(window.id).unwrap().active_tab(), Some(tab_id));
        state
            .dispatch(CloseTab {
                window_id: window.id,
                tab_id,
            })
            .unwrap();
    }
    assert_eq!(state.window(window.id).unwrap().active_tab(), None);
}

#[test]
#[ignore = "manual release timing; no wall-clock threshold in CI"]
fn measure_layout_restore() {
    use std::{hint::black_box, time::Instant};

    let initial = profiles();
    for count in [100, 1_000, 4_000] {
        let windows = [mixed_layout(count)];
        let mut samples = Vec::new();
        for _ in 0..101 {
            let mut state = initial.clone();
            let start = Instant::now();
            state
                .restore_profile_layout(profile_id(1), black_box(&windows))
                .unwrap();
            samples.push(start.elapsed());
            black_box(state);
        }
        let first = samples.remove(0);
        samples.sort_unstable();
        println!(
            "{count}: first {first:?}; warm p50 {:?} p95 {:?} p99 {:?}",
            samples[49], samples[94], samples[98]
        );
    }
}
