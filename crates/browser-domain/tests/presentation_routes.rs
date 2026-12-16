use std::num::NonZeroU64;

use browser_domain::{
    BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    presentation::{Activation, ActivationError, FrameStamp, Presentation},
    registry::{Binding, Registry, ViewId},
};

struct Scenario {
    state: BrowserState,
    window: WindowId,
    registry: Registry,
    a: Binding,
    b: Binding,
}

fn two_tabs() -> Scenario {
    let mut state = BrowserState::default();
    let profile = ProfileId::new(1).unwrap();
    let workspace = WorkspaceId::new(1).unwrap();
    let window = WindowId::new(1).unwrap();
    let a = TabId::new(1).unwrap();
    let b = TabId::new(2).unwrap();
    for command in [
        BrowserCommand::CreateProfile {
            id: profile,
            name: "Default".into(),
        },
        BrowserCommand::CreateWorkspace {
            id: workspace,
            profile_id: profile,
            name: "Local".into(),
        },
        BrowserCommand::OpenWindow {
            id: window,
            profile_id: profile,
            workspace_id: workspace,
        },
        BrowserCommand::OpenTab {
            id: a,
            window_id: window,
        },
        BrowserCommand::OpenTab {
            id: b,
            window_id: window,
        },
    ] {
        state.dispatch(command).unwrap();
    }

    let mut registry = Registry::default();
    let a = registry
        .bind(&state, window, a, ViewId::new(1).unwrap())
        .unwrap();
    let b = registry
        .bind(&state, window, b, ViewId::new(2).unwrap())
        .unwrap();
    Scenario {
        state,
        window,
        registry,
        a,
        b,
    }
}

fn capture(activation: &Activation, number: u64) -> FrameStamp {
    activation.stamp(NonZeroU64::new(number).unwrap())
}

#[test]
fn one_activation_accepts_advances_and_ignores_repeats_and_late_frames() {
    let Scenario { registry, a, .. } = two_tabs();
    let mut presentation = Presentation::default();
    let active = presentation.activate(&registry, a).unwrap();
    let first = capture(&active, 1);
    let next = capture(&active, 3);

    assert_eq!(first.activation().binding(), a);
    assert_eq!(first.activation().engine_epoch(), registry.engine_epoch());
    assert_eq!(first.sequence().get(), 1);
    assert!(presentation.accept(&registry, &first));
    assert!(presentation.accept(&registry, &next));
    assert!(!presentation.accept(&registry, &next));
    assert!(!presentation.accept(&registry, &capture(&active, 2)));
    assert!(presentation.accept(&registry, &capture(&active, 4)));
}

#[test]
fn a_to_b_to_a_accepts_only_frames_from_the_new_activation() {
    let Scenario { registry, a, b, .. } = two_tabs();
    let mut presentation = Presentation::default();
    let first_a = presentation.activate(&registry, a).unwrap();
    let queued_a = capture(&first_a, 9);
    assert!(presentation.accept(&registry, &capture(&first_a, 1)));

    let shown_b = presentation.activate(&registry, b).unwrap();
    let queued_b = capture(&shown_b, 4);
    assert!(!presentation.accept(&registry, &queued_a));
    assert!(presentation.accept(&registry, &capture(&shown_b, 1)));

    let returned_a = presentation.activate(&registry, a).unwrap();
    assert_eq!(returned_a.binding(), first_a.binding());
    assert_eq!(returned_a.engine_epoch(), first_a.engine_epoch());
    assert!(returned_a.number() > shown_b.number());
    assert!(!presentation.accept(&registry, &queued_a));
    assert!(!presentation.accept(&registry, &queued_b));
    assert!(presentation.accept(&registry, &capture(&returned_a, 1)));
}

#[test]
fn detaching_a_view_invalidates_its_captures_even_before_a_new_activation() {
    let Scenario {
        state,
        window,
        mut registry,
        a,
        ..
    } = two_tabs();
    let mut presentation = Presentation::default();
    let active = presentation.activate(&registry, a).unwrap();
    let queued = capture(&active, 2);
    assert!(registry.detach(a));
    assert!(!presentation.accept(&registry, &queued));
    assert_eq!(
        presentation.activate(&registry, a).unwrap_err(),
        ActivationError::StaleBinding
    );

    let rebound = registry.bind(&state, window, a.tab(), a.view()).unwrap();
    let replacement = presentation.activate(&registry, rebound).unwrap();
    assert_ne!(replacement.binding(), active.binding());
    assert_eq!(replacement.engine_epoch(), active.engine_epoch());
    assert!(presentation.accept(&registry, &capture(&replacement, 1)));
    assert!(!presentation.accept(&registry, &queued));
}

#[test]
fn captures_from_a_replaced_engine_are_not_current() {
    let Scenario {
        state,
        window,
        mut registry,
        a,
        ..
    } = two_tabs();
    let mut presentation = Presentation::default();
    let old = presentation.activate(&registry, a).unwrap();
    let queued = capture(&old, 1);

    assert_eq!(registry.invalidate_engine(old.engine_epoch()), Ok(true));
    assert!(!presentation.accept(&registry, &queued));
    let new_binding = registry.bind(&state, window, a.tab(), a.view()).unwrap();
    let new = presentation.activate(&registry, new_binding).unwrap();
    assert_ne!(new.engine_epoch(), old.engine_epoch());
    assert!(presentation.accept(&registry, &capture(&new, 1)));
    assert!(!presentation.accept(&registry, &queued));
}

#[test]
fn two_presentations_do_not_alias_even_with_the_same_binding_and_activation_number() {
    let Scenario { registry, a, .. } = two_tabs();
    let mut left = Presentation::default();
    let mut right = Presentation::default();
    let l = left.activate(&registry, a).unwrap();
    let r = right.activate(&registry, a).unwrap();
    assert_eq!(l.number(), r.number());
    assert_eq!(l.binding(), r.binding());
    assert_eq!(l.engine_epoch(), r.engine_epoch());

    assert!(!left.accept(&registry, &capture(&r, 1)));
    assert!(!right.accept(&registry, &capture(&l, 1)));
    assert!(left.accept(&registry, &capture(&l, 1)));
    assert!(right.accept(&registry, &capture(&r, 1)));
}

#[test]
fn a_deactivated_presentation_does_not_accept_frames_until_a_new_activation() {
    let Scenario { registry, a, .. } = two_tabs();
    let mut presentation = Presentation::default();
    let before = presentation.activate(&registry, a).unwrap();
    let queued = capture(&before, 2);

    presentation.deactivate();
    assert!(!presentation.accept(&registry, &queued));
    let after = presentation.activate(&registry, a).unwrap();
    assert!(after.number() > before.number());
    assert!(!presentation.accept(&registry, &queued));
    assert!(presentation.accept(&registry, &capture(&after, 1)));
}

#[test]
fn view_reuse_after_close_rejects_late_frames_across_activation() {
    let Scenario {
        mut state,
        window,
        mut registry,
        a,
        b,
    } = two_tabs();
    let mut presentation = Presentation::default();
    let loading = registry.navigate(b).unwrap();
    let showing = presentation.activate(&registry, b).unwrap();
    let queued = capture(&showing, 9);

    state
        .dispatch(BrowserCommand::CloseTab {
            window_id: window,
            tab_id: b.tab(),
        })
        .unwrap();
    assert!(registry.detach(b));
    assert_eq!(state.window(window).unwrap().active_tab(), Some(a.tab()));

    state
        .dispatch(BrowserCommand::CreateTab { window_id: window })
        .unwrap();
    let new_tab = state.window(window).unwrap().active_tab().unwrap();
    assert_ne!(new_tab, b.tab());
    let replacement = registry.bind(&state, window, new_tab, b.view()).unwrap();
    let new_load = registry.navigate(replacement).unwrap();

    // The presenter still holds the old activation while the view already
    // belongs to another tab. Checking only the view ID would accept this frame.
    assert!(!presentation.accept(&registry, &queued));
    let active = presentation.activate(&registry, replacement).unwrap();
    assert!(!registry.complete(loading));
    assert!(!presentation.accept(&registry, &queued));
    assert!(presentation.accept(&registry, &capture(&active, 1)));
    assert!(registry.complete(new_load));
}
