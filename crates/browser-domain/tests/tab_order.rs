use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, MoveTab, OpenTab, OpenWindow,
    },
    BrowserError::{TabNotFound, TabNotInWindow, WindowNotFound},
    BrowserEvent::TabMoved,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
};

fn setup() -> (BrowserState, WindowId, [TabId; 4], WindowId, TabId) {
    let mut state = BrowserState::default();
    let first = WindowId::new(1).unwrap();
    let other = WindowId::new(2).unwrap();
    let tabs = [1, 2, 3, 4].map(|id| TabId::new(id).unwrap());
    let foreign = TabId::new(5).unwrap();
    for window_id in [first, other] {
        let profile_id = ProfileId::new(window_id.get()).unwrap();
        let workspace_id = WorkspaceId::new(window_id.get()).unwrap();
        for command in [
            CreateProfile {
                id: profile_id,
                name: format!("Profile {}", profile_id.get()),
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
        ] {
            state.dispatch(command).unwrap();
        }
    }
    for id in tabs {
        state
            .dispatch(OpenTab {
                id,
                window_id: first,
            })
            .unwrap();
    }
    state
        .dispatch(OpenTab {
            id: foreign,
            window_id: other,
        })
        .unwrap();
    (state, first, tabs, other, foreign)
}

#[test]
fn moving_before_each_anchor_or_to_end_is_replayable_and_idempotent() {
    let (initial, window_id, tabs, other, _) = setup();
    for tab_id in tabs {
        for before in tabs.into_iter().map(Some).chain([None]) {
            let mut expected = tabs.to_vec();
            if before != Some(tab_id) {
                expected.retain(|&id| id != tab_id);
                let dest = expected
                    .iter()
                    .position(|&id| Some(id) == before)
                    .unwrap_or(expected.len());
                expected.insert(dest, tab_id);
            }

            let mut state = initial.clone();
            let command = MoveTab {
                window_id,
                tab_id,
                before,
            };
            let events = state.dispatch(command.clone()).unwrap();
            assert_eq!(
                events,
                vec![TabMoved {
                    window_id,
                    tab_id,
                    before
                }]
            );
            let window = state.window(window_id).unwrap();
            assert_eq!(window.tabs(), expected);
            assert_eq!(window.active_tab(), tabs.last().copied());
            assert_eq!(state.window(other), initial.window(other));
            assert_eq!(state.tab(tab_id), initial.tab(tab_id));

            let mut replay = initial.clone();
            for event in events {
                replay.reduce(event).unwrap();
            }
            assert_eq!(state, replay);
            state.dispatch(command).unwrap();
            assert_eq!(state, replay);
        }
    }
}

#[test]
fn rearranging_the_strip_keeps_closed_history_and_activation_order() {
    let (mut state, window_id, [a, b, c, d], _, _) = setup();
    let close = |tab_id| CloseTab { window_id, tab_id };
    for tab_id in [a, c] {
        state.dispatch(ActivateTab { window_id, tab_id }).unwrap();
    }
    state.dispatch(close(b)).unwrap();
    state
        .dispatch(MoveTab {
            window_id,
            tab_id: c,
            before: None,
        })
        .unwrap();

    let window = state.window(window_id).unwrap();
    // Closing C must return to A, not its new neighbor D.
    assert_eq!(window.tabs(), &[a, d, c]);
    assert_eq!(window.recently_closed(), &[b]);
    assert_eq!(window.active_tab(), Some(c));
    for (closed, next) in [(c, a), (a, d)] {
        state.dispatch(close(closed)).unwrap();
        assert_eq!(state.window(window_id).unwrap().active_tab(), Some(next));
    }
}

#[test]
fn invalid_moves_leave_both_profiles_unchanged_on_dispatch_and_replay() {
    let (mut state, first, [a, b, c, _], other, foreign) = setup();
    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: c,
        })
        .unwrap();
    let missing = TabId::new(99).unwrap();
    let unknown = WindowId::new(99).unwrap();
    let original = state.clone();
    for (window_id, tab_id, before, error) in [
        (unknown, a, None, WindowNotFound),
        (first, missing, Some(b), TabNotFound),
        (first, a, Some(missing), TabNotFound),
        (first, c, Some(c), TabNotFound),
        (first, a, Some(c), TabNotFound),
        (first, foreign, Some(b), TabNotInWindow),
        (first, a, Some(foreign), TabNotInWindow),
        (other, a, None, TabNotInWindow),
    ] {
        assert_eq!(
            state.dispatch(MoveTab {
                window_id,
                tab_id,
                before
            }),
            Err(error)
        );
        assert_eq!(state, original);
        assert_eq!(
            state.reduce(TabMoved {
                window_id,
                tab_id,
                before
            }),
            Err(error)
        );
        assert_eq!(state, original);
    }
}

#[test]
fn tab_ranges_follow_current_strip_order_in_both_directions_not_recency() {
    let (mut state, window_id, [a, b, c, d], _, _) = setup();
    assert_eq!(
        state.window(window_id).unwrap().tab_range(b, d),
        Some([b, c, d].as_slice())
    );
    state
        .dispatch(ActivateTab {
            window_id,
            tab_id: a,
        })
        .unwrap();
    state
        .dispatch(MoveTab {
            window_id,
            tab_id: d,
            before: Some(a),
        })
        .unwrap();

    let window = state.window(window_id).unwrap();
    assert_eq!(window.tabs(), &[d, a, b, c]);
    assert_eq!(window.tab_range(b, d), Some([d, a, b].as_slice()));
    assert_eq!(window.tab_range(d, b), Some([d, a, b].as_slice()));
    assert_eq!(window.tab_range(b, b), Some([b].as_slice()));
    assert_eq!(window.tab_range(c, d), Some(window.tabs()));
    assert_eq!(window.active_tab(), Some(a));
}

#[test]
fn a_missing_closed_or_foreign_endpoint_never_selects_a_partial_range() {
    let (mut state, window_id, [a, b, c, d], other, foreign) = setup();
    state
        .dispatch(CloseTab {
            window_id,
            tab_id: b,
        })
        .unwrap();
    let window = state.window(window_id).unwrap();
    assert_eq!(window.tab_range(a, d), Some([a, c, d].as_slice()));
    for id in [b, foreign, TabId::new(99).unwrap()] {
        assert_eq!(window.tab_range(a, id), None);
        assert_eq!(window.tab_range(id, d), None);
        assert_eq!(window.tab_range(id, id), None);
    }
    assert_eq!(state.window(other).unwrap().tab_range(a, d), None);
}
