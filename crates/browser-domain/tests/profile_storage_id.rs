use browser_domain::profile_storage_id::ProfileStorageId;
use std::{
    ffi::OsStr,
    path::{Component, Path},
};

#[test]
fn nil_is_not_a_persistent_profile_identity() {
    assert!(ProfileStorageId::from_uuid_bits(0).is_none());
    for bits in [1, 0x0011_2233_4455_4677_8899_aabb_ccdd_eeff, u128::MAX] {
        assert_eq!(
            ProfileStorageId::from_uuid_bits(bits).unwrap().uuid_bits(),
            bits
        );
    }
}

#[test]
fn canonical_component_keeps_the_uuid_grouping_and_leading_zeroes() {
    for (bits, expected) in [
        (1, "00000000-0000-0000-0000-000000000001"),
        (
            0x0011_2233_4455_4677_8899_aabb_ccdd_eeff,
            "00112233-4455-4677-8899-aabbccddeeff",
        ),
        (u128::MAX, "ffffffff-ffff-ffff-ffff-ffffffffffff"),
    ] {
        let id = ProfileStorageId::from_uuid_bits(bits).unwrap();
        assert_eq!(id.to_string(), expected);
    }
}

#[test]
fn distinct_profiles_get_distinct_single_relative_components() {
    let first = ProfileStorageId::from_uuid_bits(1 << 64)
        .unwrap()
        .to_string();
    let second = ProfileStorageId::from_uuid_bits(1 << 48)
        .unwrap()
        .to_string();
    assert_ne!(first, second);
    for component in [&first, &second] {
        let mut segments = Path::new(component).components();
        assert_eq!(
            segments.next(),
            Some(Component::Normal(OsStr::new(component)))
        );
        assert_eq!(segments.next(), None);
        let path = Path::new("profiles").join(component);
        assert_eq!(path.parent(), Some(Path::new("profiles")));
        assert_eq!(path.file_name(), Some(OsStr::new(component)));
    }
}
