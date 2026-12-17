use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        ReportWindowFocus, SetSplit,
    },
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{Binding, Registry, ViewId},
    split::{Axis, Split},
};

fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

struct Scenario {
    state: BrowserState,
    registry: Registry,
    bindings: [Binding; 3],
    pair: Split,
}

fn setup() -> Scenario {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    for command in [
        CreateProfile {
            id: profile_id,
            name: "Profile".into(),
        },
        CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "Workspace".into(),
        },
        OpenWindow {
            id: window(1),
            profile_id,
            workspace_id,
        },
        OpenWindow {
            id: window(2),
            profile_id,
            workspace_id,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    let mut registry = Registry::default();
    let bindings = [(1, window(1)), (2, window(1)), (3, window(2))].map(|(n, window_id)| {
        let id = tab(n);
        state.dispatch(OpenTab { id, window_id }).unwrap();
        registry
            .bind(&state, window_id, id, ViewId::new(n).unwrap())
            .unwrap()
    });
    let pair = Split::new([tab(1), tab(2)], Axis::Horizontal, 60).unwrap();
    state
        .dispatch(SetSplit {
            window_id: window(1),
            split: Some(pair),
        })
        .unwrap();
    Scenario {
        state,
        registry,
        bindings,
        pair,
    }
}

fn report_focus(state: &mut BrowserState, window_id: WindowId, focused: bool) {
    state
        .dispatch(ReportWindowFocus { window_id, focused })
        .unwrap();
}

#[test]
fn only_the_active_visible_pane_matches_at_its_current_position() {
    let Scenario {
        mut state,
        registry,
        bindings: [a, b, _],
        pair,
    } = setup();
    let id = window(1);
    assert_eq!(registry.visible_binding(&state, id, 0), Some(a));
    assert_eq!(registry.visible_binding(&state, id, 1), Some(b));
    assert!(!registry.matches_focused_pane(&state, id, 1, b));

    report_focus(&mut state, id, true);
    assert!(registry.matches_focused_pane(&state, id, 1, b));
    assert!(!registry.matches_focused_pane(&state, id, 0, a));

    state
        .dispatch(ActivateTab {
            window_id: id,
            tab_id: a.tab(),
        })
        .unwrap();
    assert!(registry.matches_focused_pane(&state, id, 0, a));
    assert!(!registry.matches_focused_pane(&state, id, 1, b));
    assert!(!registry.matches_focused_pane(&state, id, usize::MAX, a));

    state
        .dispatch(SetSplit {
            window_id: id,
            split: Some(pair.swapped()),
        })
        .unwrap();
    assert!(!registry.matches_focused_pane(&state, id, 0, a));
    assert!(registry.matches_focused_pane(&state, id, 1, a));
}

#[test]
fn changing_window_focus_and_closing_a_tab_drop_the_old_target() {
    let Scenario {
        mut state,
        registry,
        bindings: [a, b, c],
        ..
    } = setup();
    let [first, second] = [window(1), window(2)];
    report_focus(&mut state, first, true);
    assert!(registry.matches_focused_pane(&state, first, 1, b));

    report_focus(&mut state, second, true);
    assert!(!registry.matches_focused_pane(&state, first, 1, b));
    assert!(!registry.matches_focused_pane(&state, second, 0, b));
    assert!(registry.matches_focused_pane(&state, second, 0, c));
    report_focus(&mut state, second, false);
    assert!(!registry.matches_focused_pane(&state, second, 0, c));

    report_focus(&mut state, first, true);
    state
        .dispatch(CloseTab {
            window_id: first,
            tab_id: b.tab(),
        })
        .unwrap();
    assert_eq!(registry.for_tab(b.tab()), Some(b));
    assert!(!registry.matches_focused_pane(&state, first, 0, b));
    assert!(!registry.matches_focused_pane(&state, first, 1, b));
    assert!(registry.matches_focused_pane(&state, first, 0, a));
}

#[test]
fn restarting_the_engine_cannot_revalidate_the_previous_binding() {
    let Scenario {
        mut state,
        mut registry,
        bindings: [_, previous, _],
        ..
    } = setup();
    let id = window(1);
    report_focus(&mut state, id, true);
    assert!(registry.matches_focused_pane(&state, id, 1, previous));

    let exited = registry.engine_epoch();
    assert_eq!(registry.invalidate_engine(exited), Ok(true));
    assert!(!registry.matches_focused_pane(&state, id, 1, previous));

    let replacement = registry
        .bind(&state, id, previous.tab(), previous.view())
        .unwrap();
    assert!(!registry.matches_focused_pane(&state, id, 1, previous));
    assert!(registry.matches_focused_pane(&state, id, 1, replacement));
}
