use browser_domain::{
    BrowserCommand::{
        CreateProfile, CreateWorkspace, MoveWorkspace, OpenTab, OpenWindow, ReportWindowFocus,
    },
    BrowserError::{DuplicateTabId, ProfileNotFound},
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    session::RestoreLayoutError::{
        Domain, ProfileHasWindows, ProfileMismatch, WorkspaceSetMismatch,
    },
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn space(n: u64) -> WorkspaceId {
    WorkspaceId::new(n).unwrap()
}

fn registered(spaces: &[u64]) -> BrowserState {
    let mut state = BrowserState::default();
    for (owner, workspaces) in [(1, spaces), (2, &[9][..])] {
        let profile_id = profile(owner);
        state
            .dispatch(CreateProfile {
                id: profile_id,
                name: "Profile".into(),
            })
            .unwrap();
        for &n in workspaces {
            state
                .dispatch(CreateWorkspace {
                    id: space(n),
                    profile_id,
                    name: "Space".into(),
                })
                .unwrap();
        }
    }
    state
}

fn open(state: &mut BrowserState, owner: u64, workspace: u64, number: u64, tab: u64) {
    let window_id = WindowId::new(number).unwrap();
    state
        .dispatch(OpenWindow {
            id: window_id,
            profile_id: profile(owner),
            workspace_id: space(workspace),
        })
        .unwrap();
    state
        .dispatch(OpenTab {
            id: TabId::new(tab).unwrap(),
            window_id,
        })
        .unwrap();
}

fn reordered() -> BrowserState {
    let mut state = registered(&[1, 2, 3]);
    state
        .dispatch(MoveWorkspace {
            profile_id: profile(1),
            workspace_id: space(3),
            before: Some(space(1)),
        })
        .unwrap();
    state
}

#[test]
fn snapshot_restores_all_spaces_including_empty_ones_and_preserves_other_profiles() {
    let mut source = reordered();
    open(&mut source, 1, 1, 4, 40);
    let saved = source.profile_layout(profile(1)).unwrap();
    assert_eq!(saved.workspace_ids(), &[space(3), space(1), space(2)]);

    let mut target = registered(&[2, 1, 3]);
    open(&mut target, 2, 9, 8, 80);
    target
        .dispatch(ReportWindowFocus {
            window_id: WindowId::new(8).unwrap(),
            focused: true,
        })
        .unwrap();
    let other = target.profile_layout(profile(2)).unwrap();
    target.restore_profile_snapshot(profile(1), &saved).unwrap();
    assert_eq!(target.profile_layout(profile(1)).unwrap(), saved);
    assert_eq!(target.profile_layout(profile(2)).unwrap(), other);
    assert_eq!(target.focused_window(), WindowId::new(8));

    // The existing windows-only entry point does not change workspace order.
    let mut windows_only = registered(&[2, 1, 3]);
    windows_only
        .restore_profile_layout(profile(1), saved.windows())
        .unwrap();
    assert_eq!(
        windows_only.profile(profile(1)).unwrap().workspace_ids(),
        &[space(2), space(1), space(3)]
    );
}

#[test]
fn the_order_also_round_trips_without_any_open_windows_or_spaces() {
    for source in [reordered(), registered(&[])] {
        let saved = source.profile_layout(profile(1)).unwrap();
        assert!(saved.windows().is_empty());
        let mut target = registered(if saved.workspace_ids().is_empty() {
            &[]
        } else {
            &[1, 2, 3]
        });
        target.restore_profile_snapshot(profile(1), &saved).unwrap();
        assert_eq!(target.profile_layout(profile(1)).unwrap(), saved);
    }
}

#[test]
fn a_different_owner_or_workspace_set_never_replaces_any_order() {
    let saved = reordered().profile_layout(profile(1)).unwrap();
    for spaces in [&[1, 2][..], &[1, 2, 4], &[1, 2, 3, 4]] {
        let mut target = registered(spaces);
        let before = target.clone();
        assert_eq!(
            target.restore_profile_snapshot(profile(1), &saved),
            Err(WorkspaceSetMismatch(profile(1)))
        );
        assert_eq!(target, before);
        assert_eq!(
            target.restore_profile_snapshot(profile(2), &saved),
            Err(ProfileMismatch)
        );
        assert_eq!(target, before);
    }
    let mut missing = BrowserState::default();
    assert_eq!(
        missing.restore_profile_snapshot(profile(1), &saved),
        Err(Domain(ProfileNotFound))
    );
    assert_eq!(missing, BrowserState::default());
}

#[test]
fn a_late_tab_collision_rolls_back_order_windows_and_allocator_together() {
    let mut source = reordered();
    open(&mut source, 1, 1, 4, u64::MAX);
    open(&mut source, 1, 2, 7, 70);
    let saved = source.profile_layout(profile(1)).unwrap();
    let mut target = registered(&[1, 2, 3]);
    open(&mut target, 2, 9, 8, 70);
    let before = target.clone();
    assert_eq!(
        target.restore_profile_snapshot(profile(1), &saved),
        Err(Domain(DuplicateTabId))
    );
    assert_eq!(target, before);
    open(&mut target, 1, 2, 9, 71);
    let before = target.clone();
    assert_eq!(
        target.restore_profile_snapshot(profile(1), &saved),
        Err(ProfileHasWindows(profile(1)))
    );
    assert_eq!(target, before);
}
