use browser_domain::TabId;

#[test]
fn rejects_reserved_zero() {
    assert_eq!(TabId::new(0), None);
}

#[test]
fn preserves_full_identifier_range() {
    for value in [1, 42, u64::MAX] {
        assert_eq!(TabId::new(value).unwrap().get(), value);
    }
}

#[test]
fn different_tabs_have_distinct_ids() {
    assert_ne!(TabId::new(1), TabId::new(2));
}
