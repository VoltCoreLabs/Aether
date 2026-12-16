use browser_domain::{
    profile_catalog::{ProfileCatalog, ProfileCatalogError},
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
