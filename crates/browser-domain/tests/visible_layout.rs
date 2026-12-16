use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow, SetSplit,
    },
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    presentation::Presentation,
    registry::{Registry, ViewId},
    split::{Axis, Split},
};
use std::num::NonZeroU64;

fn tab(n: u64) -> TabId {
    TabId::new(n).unwrap()
}

fn setup() -> (BrowserState, WindowId, Split) {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let window_id = WindowId::new(1).unwrap();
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
            id: window_id,
            profile_id,
            workspace_id,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    assert!(state.window(window_id).unwrap().visible_layout().is_none());
    for id in (1..=3).map(tab) {
        state.dispatch(OpenTab { id, window_id }).unwrap();
    }
    let split = Split::new([tab(3), tab(1)], Axis::Vertical, 35).unwrap();
    state
        .dispatch(SetSplit {
            window_id,
            split: Some(split),
        })
        .unwrap();
    (state, window_id, split)
}

fn assert_layout(state: &BrowserState, window_id: WindowId, focus: TabId, split: Option<Split>) {
    let before = state.clone();
    let layout = state.window(window_id).unwrap().visible_layout().unwrap();
    assert_eq!(layout.focused_tab(), focus);
    assert_eq!(layout.split(), split);
    if let Some(pair) = split {
        assert_eq!(layout.tabs(), pair.tabs());
    } else {
        assert_eq!(layout.tabs(), [focus]);
    }
    assert_eq!(layout.tabs().iter().filter(|&&id| id == focus).count(), 1);
    assert_eq!(*state, before);
}

#[test]
fn focus_changes_without_reordering_the_pair_and_a_third_tab_only_hides_it() {
    let (mut state, window_id, pair) = setup();
    assert_layout(&state, window_id, tab(3), Some(pair));
    for (n, visible) in [(1, Some(pair)), (2, None), (3, Some(pair))] {
        state
            .dispatch(ActivateTab {
                window_id,
                tab_id: tab(n),
            })
            .unwrap();
        assert_layout(&state, window_id, tab(n), visible);
        assert_eq!(state.window(window_id).unwrap().split(), Some(pair));
    }
    let changed = pair.resized(60).unwrap().swapped();
    state
        .dispatch(SetSplit {
            window_id,
            split: Some(changed),
        })
        .unwrap();
    assert_layout(&state, window_id, tab(3), Some(changed));
    state
        .dispatch(SetSplit {
            window_id,
            split: None,
        })
        .unwrap();
    assert_layout(&state, window_id, tab(3), None);
    assert_eq!(state.focused_window(), None);
}

#[test]
fn closing_a_member_hands_focus_to_its_sibling_only_when_the_pair_is_active() {
    for active in [2, 3] {
        let (mut state, window_id, _) = setup();
        state
            .dispatch(ActivateTab {
                window_id,
                tab_id: tab(active),
            })
            .unwrap();
        state
            .dispatch(CloseTab {
                window_id,
                tab_id: tab(3),
            })
            .unwrap();
        let focused = if active == 3 { tab(1) } else { tab(2) };
        assert_layout(&state, window_id, focused, None);
        assert_eq!(state.window(window_id).unwrap().split(), None);
    }
}

#[test]
fn both_visible_tabs_have_independent_capture_routes_even_after_swap() {
    let (mut state, window_id, pair) = setup();
    let mut registry = Registry::default();
    let mut panes = [Presentation::default(), Presentation::default()];
    let original = state.window(window_id).unwrap().visible_layout().unwrap();
    let mut captures = Vec::new();
    for (pane, (&id, view)) in panes.iter_mut().zip(original.tabs().iter().zip([11, 12])) {
        let binding = registry
            .bind(&state, window_id, id, ViewId::new(view).unwrap())
            .unwrap();
        captures.push(pane.activate(&registry, binding).unwrap());
    }
    assert!(registry.for_tab(tab(2)).is_none());
    let seq = NonZeroU64::MIN;
    for (position, pane) in panes.iter_mut().enumerate() {
        assert!(!pane.accept(&registry, &captures[1 - position].stamp(seq)));
        assert!(pane.accept(&registry, &captures[position].stamp(seq)));
    }

    state
        .dispatch(SetSplit {
            window_id,
            split: Some(pair.swapped()),
        })
        .unwrap();
    let swapped = state.window(window_id).unwrap().visible_layout().unwrap();
    for (position, (pane, &id)) in panes.iter_mut().zip(swapped.tabs()).enumerate() {
        let binding = registry.for_tab(id).unwrap();
        assert_eq!(binding, captures[1 - position].binding());
        let next = pane.activate(&registry, binding).unwrap();
        for previous in &captures {
            assert!(!pane.accept(&registry, &previous.stamp(NonZeroU64::new(2).unwrap())));
        }
        assert!(pane.accept(&registry, &next.stamp(seq)));
    }
}
