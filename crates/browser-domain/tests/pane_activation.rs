use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CloseWindow, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
        ReportWindowFocus, SetSplit,
    },
    BrowserEvent::TabActivated,
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    split::{Axis, Split, VisibleLayout},
};

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn window(n: u64) -> WindowId {
    WindowId::new(n).unwrap()
}

fn setup(axis: Axis) -> (BrowserState, Split) {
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
            name: "Space".into(),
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
    for (n, window_id) in [
        (1, window(1)),
        (2, window(1)),
        (3, window(1)),
        (4, window(2)),
        (5, window(2)),
    ] {
        state
            .dispatch(OpenTab {
                id: tab(n),
                window_id,
            })
            .unwrap();
    }
    let split = Split::new([tab(3), tab(1)], axis, 35).unwrap();
    state
        .dispatch(SetSplit {
            window_id: window(1),
            split: Some(split),
        })
        .unwrap();
    state
        .dispatch(SetSplit {
            window_id: window(2),
            split: Split::new([tab(5), tab(4)], axis, 35),
        })
        .unwrap();
    state
        .dispatch(ReportWindowFocus {
            window_id: window(1),
            focused: true,
        })
        .unwrap();
    (state, split)
}

fn layout(state: &BrowserState, id: WindowId) -> VisibleLayout {
    state.window(id).unwrap().visible_layout().unwrap()
}

#[test]
fn the_other_pane_activates_through_dispatch_and_preserves_order_on_both_axes() {
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let (mut state, split) = setup(axis);
        let id = window(1);
        let shown = layout(&state, id);
        let before = state.clone();
        let other_window = layout(&state, window(2));
        let strip = state.window(id).unwrap().tabs().to_vec();

        let command = shown.activation_command(&state, id, 1).unwrap();
        assert_eq!(state, before);
        assert_eq!(
            state.dispatch(command).unwrap(),
            [TabActivated {
                window_id: id,
                tab_id: tab(1)
            }]
        );
        let updated = layout(&state, id);
        assert_eq!(updated.tabs(), [tab(3), tab(1)]);
        assert_eq!(updated.focused_tab(), tab(1));
        assert_eq!(updated.split(), Some(split));
        assert_eq!(state.window(id).unwrap().tabs(), strip);
        assert_eq!(layout(&state, window(2)), other_window);
        assert_eq!(state.focused_window(), Some(id));
        // A report captured before the focus change must not re-select anything.
        assert!(shown.activation_command(&state, id, 0).is_none());
        assert!(shown.activation_command(&state, id, 1).is_none());
    }
}

#[test]
fn the_active_pane_and_out_of_bound_indexes_are_no_ops() {
    let (state, _) = setup(Axis::Vertical);
    let id = window(1);
    let shown = layout(&state, id);
    for pane in [0, 2, usize::MAX] {
        assert!(shown.activation_command(&state, id, pane).is_none());
    }
}

#[test]
fn a_changed_layout_does_not_replace_the_original_target() {
    let (state, split) = setup(Axis::Horizontal);
    let id = window(1);
    let shown = layout(&state, id);
    for change in [
        SetSplit {
            window_id: id,
            split: Some(split.swapped()),
        },
        SetSplit {
            window_id: id,
            split: split.resized(60),
        },
        ActivateTab {
            window_id: id,
            tab_id: tab(2),
        },
        CloseTab {
            window_id: id,
            tab_id: tab(1),
        },
    ] {
        let mut changed = state.clone();
        changed.dispatch(change).unwrap();
        assert_ne!(layout(&changed, id), shown);
        assert!(shown.activation_command(&changed, id, 1).is_none());
    }
}

#[test]
fn only_the_live_focused_window_can_use_its_snapshot() {
    let (state, _) = setup(Axis::Horizontal);
    let id = window(1);
    let shown = layout(&state, id);
    for change in [
        ReportWindowFocus {
            window_id: id,
            focused: false,
        },
        ReportWindowFocus {
            window_id: window(2),
            focused: true,
        },
        CloseWindow { window_id: id },
    ] {
        let mut changed = state.clone();
        changed.dispatch(change).unwrap();
        assert!(shown.activation_command(&changed, id, 1).is_none());
        assert!(shown.activation_command(&changed, window(2), 1).is_none());
    }
}
