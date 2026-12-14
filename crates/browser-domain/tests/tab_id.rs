use browser_domain::{ProfileId, TabId, WindowId, WorkspaceId};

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

#[test]
fn domain_ids_share_the_nonzero_full_range() {
    assert_eq!(ProfileId::new(0), None);
    assert_eq!(WorkspaceId::new(0), None);
    assert_eq!(WindowId::new(0), None);
    assert_eq!(ProfileId::new(u64::MAX).unwrap().get(), u64::MAX);
    assert_eq!(WorkspaceId::new(u64::MAX).unwrap().get(), u64::MAX);
    assert_eq!(WindowId::new(u64::MAX).unwrap().get(), u64::MAX);
}
