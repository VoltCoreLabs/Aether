use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
};
use browser_platform::{AppRoots, PlatformRoots, ProfilePathError};
use std::path::PathBuf;

fn base() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\aether-fixture")
    } else {
        PathBuf::from("/aether-fixture")
    }
}

fn live(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn fixture() -> (BrowserState, ProfileBindings) {
    let mut state = BrowserState::default();
    for id in [live(1), live(2)] {
        state
            .dispatch(CreateProfile {
                id,
                name: "Profile".into(),
            })
            .unwrap();
    }
    let id = ProfileStorageId::from_uuid_bits(2).unwrap();
    let catalog = ProfileCatalog::from_entries([(id, "Profile".into())]).unwrap();
    let bindings = catalog.bind_profiles(&state, [(id, live(1))]).unwrap();
    (state, bindings)
}

#[test]
fn explicit_binding_for_this_opening_preserves_the_lexical_layout() {
    let roots = AppRoots::resolve(PlatformRoots::Windows {
        local_app_data: Some(&base()),
    })
    .unwrap();
    let (state, bindings) = fixture();
    let paths = roots
        .verified_profile_paths(&state, &bindings, live(1))
        .unwrap();
    let expected = base()
        .join("Aether")
        .join("profiles")
        .join("00000000-0000-0000-0000-000000000002");
    assert_eq!(paths.root(), expected);
    assert_eq!(paths.database(), expected.join("browser.sqlite"));
    assert_eq!(paths.sessions(), expected.join("sessions"));
    assert_eq!(paths.engine_data(), expected.join("engine-data"));
    assert_eq!(
        roots
            .verified_profile_paths(&state.clone(), &bindings, live(1))
            .unwrap(),
        paths
    );
    assert_eq!(
        roots.bound_profile_paths(&bindings, live(1)).unwrap(),
        paths
    );
}

#[test]
fn unchecked_numeric_matches_from_another_replay_or_a_private_profile_do_not_resolve() {
    let roots = AppRoots::resolve(PlatformRoots::Linux {
        home: None,
        data_home: Some(&base().join("data")),
        config_home: Some(&base().join("config")),
        cache_home: Some(&base().join("cache")),
    })
    .unwrap();
    let (state, bindings) = fixture();
    let (independent, _) = fixture();
    let mut producer = BrowserState::default();
    let mut replay = BrowserState::default();
    for id in [live(1), live(2)] {
        for event in producer
            .dispatch(CreateProfile {
                id,
                name: "Profile".into(),
            })
            .unwrap()
        {
            replay.reduce(event).unwrap();
        }
    }
    assert_eq!(state, independent);
    assert_eq!(state, replay);
    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: live(1),
            name: "Profile".into(),
        })
        .unwrap();
    let expected = Err(ProfilePathError::UnboundProfile);
    for model in [&independent, &replay, &private] {
        assert_eq!(
            roots.verified_profile_paths(model, &bindings, live(1)),
            expected
        );
    }
    assert_eq!(
        roots.verified_profile_paths(&state, &bindings, live(2)),
        expected
    );
    assert_eq!(
        roots.verified_profile_paths(&state, &bindings, live(9)),
        expected
    );
    assert!(roots.bound_profile_paths(&bindings, live(1)).is_ok());
}

#[test]
fn a_verified_binding_does_not_fall_back_to_another_root() {
    let (state, bindings) = fixture();
    let mut roots = AppRoots {
        data: base().join("data"),
        config: base().join("config"),
        cache: base().join("cache"),
    };
    let expected = roots
        .data
        .join("profiles")
        .join("00000000-0000-0000-0000-000000000002");
    assert_eq!(
        roots
            .verified_profile_paths(&state, &bindings, live(1))
            .unwrap()
            .root(),
        expected
    );
    for data in [PathBuf::new(), PathBuf::from("relative")] {
        roots.data = data;
        assert_eq!(
            roots.verified_profile_paths(&state, &bindings, live(1)),
            Err(ProfilePathError::RelativeDataRoot)
        );
    }
}
