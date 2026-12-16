use browser_domain::{
    BrowserCommand, BrowserState, ProfileId,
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

fn storage(n: u128) -> ProfileStorageId {
    ProfileStorageId::from_uuid_bits(n).unwrap()
}

fn bindings() -> ProfileBindings {
    let catalog =
        ProfileCatalog::from_entries((1..=3).map(|n| (storage(n), "Identical".into()))).unwrap();
    let mut state = BrowserState::default();
    for n in 1..=3 {
        state
            .dispatch(BrowserCommand::CreateProfile {
                id: live(n),
                name: "Identical".into(),
            })
            .unwrap();
    }
    catalog
        .bind_profiles(&state, [(storage(2), live(1)), (storage(1), live(2))])
        .unwrap()
}

#[test]
fn windows_paths_use_explicit_bindings_not_live_numbers_or_names() {
    let local = base().join("Local");
    let roots = AppRoots::resolve(PlatformRoots::Windows {
        local_app_data: Some(&local),
    })
    .unwrap();
    let bindings = bindings();
    for (profile, uuid) in [
        (live(1), "00000000-0000-0000-0000-000000000002"),
        (live(2), "00000000-0000-0000-0000-000000000001"),
    ] {
        let expected = local.join("Aether").join("profiles").join(uuid);
        let paths = roots.bound_profile_paths(&bindings, profile).unwrap();
        assert_eq!(paths.root(), expected);
        assert_eq!(paths.database(), expected.join("browser.sqlite"));
        assert_eq!(paths.sessions(), expected.join("sessions"));
        assert_eq!(paths.engine_data(), expected.join("engine-data"));
    }
}

#[test]
fn xdg_paths_stay_under_data_even_when_config_and_cache_have_different_roots() {
    let data = base().join("data");
    let config = base().join("config");
    let cache = base().join("cache");
    let roots = AppRoots::resolve(PlatformRoots::Linux {
        home: None,
        data_home: Some(&data),
        config_home: Some(&config),
        cache_home: Some(&cache),
    })
    .unwrap();
    let paths = roots.bound_profile_paths(&bindings(), live(1)).unwrap();
    let expected = data
        .join("aether")
        .join("profiles")
        .join("00000000-0000-0000-0000-000000000002");
    assert_eq!(paths.root(), expected);
    assert_eq!(paths.database(), expected.join("browser.sqlite"));
    assert_eq!(paths.sessions(), expected.join("sessions"));
    assert_eq!(paths.engine_data(), expected.join("engine-data"));
}

#[test]
fn the_same_storage_identity_survives_a_new_live_id_after_restart() {
    let roots = AppRoots::resolve(PlatformRoots::Windows {
        local_app_data: Some(&base()),
    })
    .unwrap();
    let original = roots.bound_profile_paths(&bindings(), live(1)).unwrap();

    let mut restarted = BrowserState::default();
    restarted
        .dispatch(BrowserCommand::CreateProfile {
            id: live(9),
            name: "Renamed".into(),
        })
        .unwrap();
    let catalog = ProfileCatalog::from_entries([(storage(2), "Renamed".into())]).unwrap();
    let rebound = catalog
        .bind_profiles(&restarted, [(storage(2), live(9))])
        .unwrap();
    assert_eq!(
        roots.bound_profile_paths(&rebound, live(9)).unwrap(),
        original
    );
    assert_eq!(
        roots.bound_profile_paths(&rebound, live(1)),
        Err(ProfilePathError::UnboundProfile)
    );
}

#[test]
fn missing_bindings_and_invalid_data_roots_never_fall_back() {
    let mut roots = AppRoots {
        data: base(),
        config: base(),
        cache: base(),
    };
    let bindings = bindings();
    // A same-numbered catalog entry exists for 3, but no pair authorizes its selection.
    for profile in [live(3), live(9)] {
        assert_eq!(
            roots.bound_profile_paths(&bindings, profile),
            Err(ProfilePathError::UnboundProfile)
        );
    }
    for relative in [PathBuf::new(), PathBuf::from("relative")] {
        roots.data = relative;
        assert_eq!(
            roots.bound_profile_paths(&bindings, live(1)),
            Err(ProfilePathError::RelativeDataRoot)
        );
    }
}
