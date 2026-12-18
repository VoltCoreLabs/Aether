use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile, CreateWorkspace, OpenTab, OpenWindow},
    BrowserError, BrowserEvent, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    essentials::{BuiltinPage, EssentialId},
};

fn profile(id: u64) -> ProfileId {
    ProfileId::new(id).unwrap()
}

fn workspace(id: u64) -> WorkspaceId {
    WorkspaceId::new(id).unwrap()
}

fn model() -> (BrowserState, Vec<BrowserEvent>) {
    let mut state = BrowserState::default();
    let mut replay = Vec::new();
    for command in [
        CreateProfile {
            id: profile(1),
            name: "Regular A".into(),
        },
        CreateProfile {
            id: profile(2),
            name: "Regular B".into(),
        },
        CreatePrivateProfile {
            id: profile(3),
            name: "Private".into(),
        },
        CreateWorkspace {
            id: workspace(1),
            profile_id: profile(1),
            name: "First".into(),
        },
        CreateWorkspace {
            id: workspace(2),
            profile_id: profile(1),
            name: "Second".into(),
        },
        CreateWorkspace {
            id: workspace(3),
            profile_id: profile(2),
            name: "Other".into(),
        },
        CreateWorkspace {
            id: workspace(4),
            profile_id: profile(3),
            name: "Private".into(),
        },
    ] {
        replay.extend(state.dispatch(command).unwrap());
    }
    (state, replay)
}

fn added_id(event: &BrowserEvent) -> EssentialId {
    let BrowserEvent::EssentialAdded { id, .. } = event else {
        panic!("expected a successful append");
    };
    *id
}

#[test]
fn workspaces_share_one_ordered_list_without_changing_the_window() {
    let (mut state, _) = model();
    let window = WindowId::new(1).unwrap();
    let tab = TabId::new(1).unwrap();
    state
        .dispatch(OpenWindow {
            id: window,
            profile_id: profile(1),
            workspace_id: workspace(1),
        })
        .unwrap();
    state
        .dispatch(OpenTab {
            id: tab,
            window_id: window,
        })
        .unwrap();
    let before_window = state.window(window).unwrap().clone();
    let before_tab = state.tab(tab).unwrap().clone();
    let before_layout = state.profile_layout(profile(1)).unwrap();
    let access = state
        .profile(profile(1))
        .unwrap()
        .essential_access()
        .unwrap();
    let other = state
        .profile(profile(2))
        .unwrap()
        .essential_access()
        .unwrap();

    let about = added_id(
        &state
            .add_essential(&access, workspace(2), BuiltinPage::About)
            .unwrap(),
    );
    let start = added_id(
        &state
            .add_essential(&access, workspace(1), BuiltinPage::Start)
            .unwrap(),
    );

    for scope in [workspace(1), workspace(2)] {
        assert!(
            state
                .essentials_for_workspace(&access, scope)
                .unwrap()
                .iter()
                .map(|pin| (pin.id(), pin.page()))
                .eq([(about, BuiltinPage::About), (start, BuiltinPage::Start)])
        );
    }
    assert!(
        state
            .essentials_for_workspace(&other, workspace(3))
            .unwrap()
            .is_empty()
    );
    assert_eq!(state.window(window), Some(&before_window));
    assert_eq!(state.tab(tab), Some(&before_tab));
    assert_eq!(state.profile_layout(profile(1)), Ok(before_layout));
}

#[test]
fn duplicates_are_atomic_and_a_removed_identity_is_never_reissued() {
    let (mut state, _) = model();
    let access = state
        .profile(profile(1))
        .unwrap()
        .essential_access()
        .unwrap();
    let scope = workspace(1);
    let first = state
        .add_essential(&access, scope, BuiltinPage::Start)
        .unwrap();
    let start = added_id(&first);
    let before = state.clone();
    assert_eq!(
        state.add_essential(&access, workspace(2), BuiltinPage::Start),
        Err(BrowserError::EssentialAlreadyPresent)
    );
    assert_eq!(state, before);

    let about = added_id(
        &state
            .add_essential(&access, scope, BuiltinPage::About)
            .unwrap(),
    );
    assert_eq!(about.get(), start.get() + 1);
    let removed = state
        .remove_essential(&access, workspace(2), start)
        .unwrap();
    let replacement = added_id(
        &state
            .add_essential(&access, scope, BuiltinPage::Start)
            .unwrap(),
    );
    assert!(replacement > about);
    let before = state.clone();
    assert_eq!(
        state.remove_essential(&access, scope, start),
        Err(BrowserError::EssentialNotFound)
    );
    assert_eq!(state.reduce(removed), Err(BrowserError::EssentialNotFound));
    assert_eq!(
        state.reduce(first),
        Err(BrowserError::UnexpectedEssentialId)
    );
    assert_eq!(state, before);
    assert!(
        state
            .essentials_for_workspace(&access, scope)
            .unwrap()
            .iter()
            .map(|pin| pin.id())
            .eq([about, replacement])
    );
}

#[test]
fn replay_recreates_pins_but_not_the_live_access_of_another_runtime() {
    let (mut state, mut events) = model();
    let access = state
        .profile(profile(1))
        .unwrap()
        .essential_access()
        .unwrap();
    let scope = workspace(1);
    events.push(
        state
            .add_essential(&access, scope, BuiltinPage::About)
            .unwrap(),
    );
    let first = added_id(events.last().unwrap());
    events.push(state.remove_essential(&access, scope, first).unwrap());
    events.push(
        state
            .add_essential(&access, scope, BuiltinPage::Start)
            .unwrap(),
    );

    let mut restored = BrowserState::default();
    for event in events {
        restored.reduce(event).unwrap();
    }
    assert_eq!(restored, state);
    assert_eq!(
        restored.essentials_for_workspace(&access, scope),
        Err(BrowserError::StaleEssentialAccess)
    );
    let before = restored.clone();
    assert_eq!(
        restored.add_essential(&access, scope, BuiltinPage::About),
        Err(BrowserError::StaleEssentialAccess)
    );
    assert_eq!(restored, before);
    let new_access = restored
        .profile(profile(1))
        .unwrap()
        .essential_access()
        .unwrap();
    assert_eq!(
        restored.essentials_for_workspace(&new_access, scope),
        state.essentials_for_workspace(&access, scope)
    );
    assert_eq!(
        state.clone().essentials_for_workspace(&access, scope),
        state.essentials_for_workspace(&access, scope)
    );
}

#[test]
fn foreign_workspaces_private_profiles_and_foreign_ids_cannot_change_the_list() {
    let (mut state, _) = model();
    let owner = state
        .profile(profile(1))
        .unwrap()
        .essential_access()
        .unwrap();
    let other = state
        .profile(profile(2))
        .unwrap()
        .essential_access()
        .unwrap();
    let id = added_id(
        &state
            .add_essential(&owner, workspace(1), BuiltinPage::About)
            .unwrap(),
    );
    let before = state.clone();
    assert_eq!(
        state.profile(profile(3)).unwrap().essential_access().err(),
        Some(BrowserError::PrivateProfile)
    );
    assert_eq!(
        state.essentials_for_workspace(&owner, workspace(3)),
        Err(BrowserError::WorkspaceProfileMismatch)
    );
    assert_eq!(
        state.add_essential(&owner, workspace(4), BuiltinPage::Start),
        Err(BrowserError::WorkspaceProfileMismatch)
    );
    assert_eq!(
        state.remove_essential(&other, workspace(3), id),
        Err(BrowserError::EssentialNotFound)
    );
    assert_eq!(
        state.add_essential(&owner, workspace(5), BuiltinPage::Start),
        Err(BrowserError::WorkspaceNotFound)
    );
    assert_eq!(
        state.reduce(BrowserEvent::EssentialAdded {
            profile_id: profile(3),
            id: EssentialId::new(id.get() + 1).unwrap(),
            page: BuiltinPage::Start
        }),
        Err(BrowserError::PrivateProfile)
    );
    assert_eq!(state, before);
}
