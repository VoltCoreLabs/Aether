use browser_domain::profile_storage_id::ProfileStorageId;
use browser_platform::{AppRoots, PlatformRoots};
use std::path::PathBuf;

fn example_root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\aether-fixture")
    } else {
        PathBuf::from("/aether-fixture")
    }
}

#[test]
fn resolved_profile_directory_uses_only_the_data_root() {
    let base = example_root();
    let data_home = base.join("data");
    let config_home = base.join("config");
    let cache_home = base.join("cache");
    let roots = AppRoots::resolve(PlatformRoots::Linux {
        home: None,
        data_home: Some(&data_home),
        config_home: Some(&config_home),
        cache_home: Some(&cache_home),
    })
    .unwrap();

    let id = ProfileStorageId::from_uuid_bits(0x01234567_89ab_cdef_0123_456789abcdef).unwrap();
    let expected = data_home
        .join("aether")
        .join("profiles")
        .join("01234567-89ab-cdef-0123-456789abcdef");
    assert_eq!(roots.profile_data_dir(id), Some(expected));
}

#[test]
fn distinct_profiles_resolve_to_distinct_stable_sibling_directories() {
    let base = example_root();
    let roots = AppRoots::resolve(PlatformRoots::Linux {
        home: Some(&base),
        data_home: None,
        config_home: None,
        cache_home: None,
    })
    .unwrap();
    let first = ProfileStorageId::from_uuid_bits(1).unwrap();
    let second = ProfileStorageId::from_uuid_bits(2).unwrap();

    let first_path = roots.profile_data_dir(first).unwrap();
    let second_path = roots.profile_data_dir(second).unwrap();
    let parent = base.join(".local/share").join("aether").join("profiles");
    assert_eq!(
        first_path,
        parent.join("00000000-0000-0000-0000-000000000001")
    );
    assert_eq!(
        second_path,
        parent.join("00000000-0000-0000-0000-000000000002")
    );
    assert_eq!(roots.profile_data_dir(first), Some(first_path));
}

#[test]
fn manually_constructed_roots_do_not_fall_back_from_non_absolute_data() {
    let base = example_root();
    let id = ProfileStorageId::from_uuid_bits(1).unwrap();
    for data in [PathBuf::new(), PathBuf::from("relative-data")] {
        let roots = AppRoots {
            data,
            config: base.join("config"),
            cache: base.join("cache"),
        };
        assert_eq!(roots.profile_data_dir(id), None);
    }
}
