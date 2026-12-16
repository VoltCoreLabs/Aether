use browser_platform::{AppRoots, PlatformRoots, RootError, RootSource};
use std::path::{Path, PathBuf};

fn example_root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\aether-fixture")
    } else {
        PathBuf::from("/aether-fixture")
    }
}

#[test]
fn linux_with_three_absolute_xdg_paths_needs_no_home() {
    let base = example_root();
    let data = base.join("xdg-data");
    let config = base.join("xdg-config");
    let cache = base.join("xdg-cache");
    for home in [None, Some(Path::new("not/an/absolute/home"))] {
        let paths = AppRoots::resolve(PlatformRoots::Linux {
            home,
            data_home: Some(&data),
            config_home: Some(&config),
            cache_home: Some(&cache),
        })
        .unwrap();
        assert_eq!(paths.data, data.join("aether"));
        assert_eq!(paths.config, config.join("aether"));
        assert_eq!(paths.cache, cache.join("aether"));
    }
}

#[test]
fn linux_falls_back_independently_for_absent_empty_and_relative_xdg_paths() {
    let base = example_root();
    let home = base.join("home");
    let custom_config = base.join("xdg-config");
    let paths = AppRoots::resolve(PlatformRoots::Linux {
        home: Some(&home),
        data_home: None,
        config_home: Some(&custom_config),
        cache_home: Some(Path::new("relative/cache")),
    })
    .unwrap();
    assert_eq!(paths.data, home.join(".local/share/aether"));
    assert_eq!(paths.config, custom_config.join("aether"));
    assert_eq!(paths.cache, home.join(".cache/aether"));

    let default_paths = AppRoots::resolve(PlatformRoots::Linux {
        home: Some(&home),
        data_home: Some(Path::new("")),
        config_home: None,
        cache_home: Some(Path::new("")),
    })
    .unwrap();
    assert_eq!(default_paths.data, home.join(".local/share/aether"));
    assert_eq!(default_paths.config, home.join(".config/aether"));
    assert_eq!(default_paths.cache, home.join(".cache/aether"));
}

#[test]
fn linux_rejects_missing_or_relative_home_when_a_fallback_is_needed() {
    let base = example_root();
    for (home, error) in [
        (None, RootError::Missing(RootSource::Home)),
        (Some(Path::new("")), RootError::Missing(RootSource::Home)),
        (Some(Path::new(".")), RootError::Relative(RootSource::Home)),
    ] {
        assert_eq!(
            AppRoots::resolve(PlatformRoots::Linux {
                home,
                data_home: Some(&base),
                config_home: Some(&base),
                cache_home: None,
            }),
            Err(error)
        );
    }
}

#[test]
fn macos_and_windows_layouts_use_only_the_supplied_policy_roots() {
    let base = example_root();
    let home = base.join("mac-home");
    let local = base.join("win-local-app-data");
    let mac = AppRoots::resolve(PlatformRoots::MacOs { home: Some(&home) }).unwrap();
    let support = home.join("Library/Application Support/Aether");
    assert_eq!(mac.data, support);
    assert_eq!(mac.config, support);
    assert_eq!(mac.cache, home.join("Library/Caches/Aether"));

    let windows = AppRoots::resolve(PlatformRoots::Windows {
        local_app_data: Some(&local),
    })
    .unwrap();
    let app = local.join("Aether");
    assert_eq!(windows.data, app);
    assert_eq!(windows.config, app);
    assert_eq!(windows.cache, app.join("cache"));
}

#[test]
fn macos_and_windows_do_not_guess_a_missing_or_relative_base() {
    for base in [None, Some(Path::new(""))] {
        assert_eq!(
            AppRoots::resolve(PlatformRoots::MacOs { home: base }),
            Err(RootError::Missing(RootSource::Home))
        );
        assert_eq!(
            AppRoots::resolve(PlatformRoots::Windows {
                local_app_data: base
            }),
            Err(RootError::Missing(RootSource::LocalAppData))
        );
    }
    let base = Some(Path::new("relative"));
    assert_eq!(
        AppRoots::resolve(PlatformRoots::MacOs { home: base }),
        Err(RootError::Relative(RootSource::Home))
    );
    assert_eq!(
        AppRoots::resolve(PlatformRoots::Windows {
            local_app_data: base
        }),
        Err(RootError::Relative(RootSource::LocalAppData))
    );
}

#[cfg(windows)]
#[test]
fn windows_rejects_drive_relative_and_rooted_without_drive() {
    for relative in [r"C:Users\example", r"\Users\example"] {
        assert_eq!(
            AppRoots::resolve(PlatformRoots::Windows {
                local_app_data: Some(Path::new(relative)),
            }),
            Err(RootError::Relative(RootSource::LocalAppData))
        );
    }
    let absolute = Path::new(r"C:\Users\fixture\AppData\Local");
    let roots = AppRoots::resolve(PlatformRoots::Windows {
        local_app_data: Some(absolute),
    })
    .unwrap();
    assert_eq!(roots.data, absolute.join("Aether"));
}
