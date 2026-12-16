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

#[test]
fn parse_preserves_every_bit_and_round_trips_the_canonical_component() {
    let high_and_low = 0x8000_0000_0000_0000_0000_0000_0000_0001_u128;
    for bits in (0..128)
        .map(|shift| 1_u128 << shift)
        .chain([high_and_low, u128::MAX])
    {
        let id = ProfileStorageId::from_uuid_bits(bits).unwrap();
        let text = id.to_string();
        let parsed = text.parse::<ProfileStorageId>().unwrap();
        assert_eq!(parsed.uuid_bits(), bits);
        assert_eq!(parsed.to_string(), text);
    }
}

#[test]
fn noncanonical_or_nil_components_return_a_value_free_error() {
    use browser_domain::profile_storage_id::ParseProfileStorageIdError;
    for input in [
        "",
        "00000000-0000-0000-0000-000000000000",
        "00112233-4455-4677-8899-AABBCCDDEEFF",
        "00112233445546778899aabbccddeeff",
        "{00112233-4455-4677-8899-aabbccddeeff}",
        "00112233-4455-4677-8899-aabbccddeeff ",
        " 00112233-4455-4677-8899-aabbccddeeff",
        "0011223-34455-4677-8899-aabbccddeeff",
        "00112233/4455-4677-8899-aabbccddeeff",
        "00112233-4455-4677-8899-aabbccddeefg",
        "00112233-4455-4677-8899-aabbccddeeé",
    ] {
        let error = input.parse::<ProfileStorageId>().unwrap_err();
        assert_eq!(error, ParseProfileStorageIdError);
        assert_eq!(error.to_string(), "invalid canonical profile ID");
    }
}

#[test]
fn parsed_catalog_ids_survive_an_explicit_live_binding_round_trip() {
    use browser_domain::{
        BrowserCommand::CreateProfile, BrowserState, ProfileId, profile_catalog::ProfileCatalog,
    };
    let text = "00112233-4455-4677-8899-aabbccddeeff";
    let storage = text.parse::<ProfileStorageId>().unwrap();
    assert_eq!(
        storage.uuid_bits(),
        0x0011_2233_4455_4677_8899_aabb_ccdd_eeff
    );
    let catalog = ProfileCatalog::from_entries([(storage, "Profile".into())]).unwrap();
    let mut state = BrowserState::default();
    let live = ProfileId::new(9).unwrap();
    state
        .dispatch(CreateProfile {
            id: live,
            name: "Live".into(),
        })
        .unwrap();
    let bindings = catalog.bind_profiles(&state, [(storage, live)]).unwrap();
    assert_eq!(bindings.live_id(storage), Some(live));
    assert_eq!(bindings.storage_id(live).unwrap().to_string(), text);
}
