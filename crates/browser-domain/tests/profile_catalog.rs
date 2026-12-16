use browser_domain::{
    BrowserCommand, BrowserState, ProfileId,
    profile_catalog::{ProfileBindingError, ProfileCatalog, ProfileCatalogError},
    profile_storage_id::ProfileStorageId,
};

fn id(bits: u128) -> ProfileStorageId {
    ProfileStorageId::from_uuid_bits(bits).unwrap()
}

#[test]
fn profiles_are_selected_by_id_even_with_equal_display_names() {
    let source = [
        (id(8), "Work".into()),
        (id(3), " Work ".into()),
        (id(5), "Home".into()),
    ];
    let catalog = ProfileCatalog::from_entries(source).unwrap();

    assert_eq!(catalog.display_name(id(3)), Some("Work"));
    assert_eq!(catalog.display_name(id(8)), Some("Work"));
    assert_eq!(catalog.display_name(id(5)), Some("Home"));
    assert_eq!(catalog.display_name(id(1)), None);
    assert_eq!(
        catalog.entries().collect::<Vec<_>>(),
        [(id(3), "Work"), (id(5), "Home"), (id(8), "Work")]
    );
}

#[test]
fn a_late_duplicate_id_rejects_the_entire_load() {
    for name in ["Work", "Different name"] {
        let result = ProfileCatalog::from_entries([
            (id(3), "Work".into()),
            (id(9), "Other profile".into()),
            (id(3), name.into()),
        ]);
        assert_eq!(result, Err(ProfileCatalogError::DuplicateId(id(3))));
    }
}

#[test]
fn missing_profiles_and_invalid_names_do_not_select_or_create_a_default() {
    let empty = ProfileCatalog::from_entries([]).unwrap();
    assert_eq!(empty.entries().len(), 0);
    assert_eq!(empty.display_name(id(1)), None);

    let result =
        ProfileCatalog::from_entries([(id(1), "Valid".into()), (id(2), "\t \u{2003}\n".into())]);
    assert_eq!(result, Err(ProfileCatalogError::EmptyName(id(2))));
}

fn live(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn profiles() -> (ProfileCatalog, BrowserState) {
    let catalog = ProfileCatalog::from_entries([
        (id(1), "Work".into()),
        (id(2), "Work".into()),
        (id(3), "Work".into()),
    ])
    .unwrap();
    let mut state = BrowserState::default();
    for n in 1..=3 {
        state
            .dispatch(BrowserCommand::CreateProfile {
                id: live(n),
                name: "Work".into(),
            })
            .unwrap();
    }
    (catalog, state)
}

#[test]
fn explicit_pairs_ignore_display_names_and_numeric_coincidences() {
    let (catalog, state) = profiles();
    let bindings = catalog
        .bind_profiles(&state, [(id(1), live(2)), (id(2), live(1))])
        .unwrap();
    assert_eq!(bindings.live_id(id(1)), Some(live(2)));
    assert_eq!(bindings.storage_id(live(2)), Some(id(1)));
    assert_eq!(bindings.live_id(id(2)), Some(live(1)));
    assert_eq!(bindings.storage_id(live(1)), Some(id(2)));
    assert_eq!(bindings.live_id(id(3)), None);
    assert_eq!(bindings.storage_id(live(3)), None);
}

#[test]
fn unknown_or_repeated_ids_reject_the_whole_binding_set() {
    use ProfileBindingError::{DuplicateLive, DuplicateStorage, UnknownLive, UnknownStorage};
    let (catalog, state) = profiles();
    for (storage, runtime, error) in [
        (id(9), live(2), UnknownStorage(id(9))),
        (id(2), live(9), UnknownLive(live(9))),
        (id(1), live(2), DuplicateStorage(id(1))),
        (id(2), live(1), DuplicateLive(live(1))),
        (id(1), live(1), DuplicateStorage(id(1))),
    ] {
        assert_eq!(
            catalog
                .bind_profiles(&state, [(id(1), live(1)), (storage, runtime)])
                .unwrap_err(),
            error
        );
    }
    let empty = catalog.bind_profiles(&state, []).unwrap();
    assert_eq!(empty.live_id(id(1)), None);
    assert_eq!(empty.storage_id(live(1)), None);
}
