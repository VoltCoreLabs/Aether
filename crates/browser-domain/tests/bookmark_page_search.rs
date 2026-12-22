use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    bookmark_folders::{BookmarkFolderError, BookmarkFolderId, BookmarkFolders, BookmarkId},
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}
fn folder(n: u64) -> BookmarkFolderId {
    BookmarkFolderId::new(n).unwrap()
}
fn page(n: u64) -> BookmarkId {
    BookmarkId::new(n).unwrap()
}

fn model() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: profile(n),
                name: "Synthetic profile".into(),
            })
            .unwrap();
    }
    state
}

fn fixture(state: &BrowserState) -> BookmarkFolders {
    let mut tree = BookmarkFolders::new(state, profile(1)).unwrap();
    tree.add_page(
        state,
        page(8),
        None,
        "Маяк Root".into(),
        "https://one.invalid/",
    )
    .unwrap();
    tree.create(state, folder(1), None, "folder-name-only".into())
        .unwrap();
    tree.add_page(
        state,
        page(6),
        Some(folder(1)),
        "Inner".into(),
        "https://two.invalid/doc?tag=Sea#Day",
    )
    .unwrap();
    tree.create(state, folder(2), Some(folder(1)), "Deep".into())
        .unwrap();
    tree.add_page(
        state,
        page(9),
        Some(folder(2)),
        "Маяк / SEA".into(),
        "https://three.invalid/sea",
    )
    .unwrap();
    tree.add_page(state, page(1), None, "Sea".into(), "https://four.invalid/")
        .unwrap();
    tree
}

#[test]
fn literal_substrings_find_titles_or_canonical_urls_in_mixed_display_order() {
    let state = model();
    let mut tree = fixture(&state);
    assert_eq!(tree.find_pages(&state, " сEa ", 10).unwrap(), []); // Cyrillic с is not Latin s.
    assert_eq!(
        tree.find_pages(&state, "  SEa ", 10).unwrap(),
        [page(6), page(9), page(1)]
    );
    assert_eq!(
        tree.find_pages(&state, "МаяК", 10).unwrap(),
        [page(8), page(9)]
    );
    assert_eq!(
        tree.find_pages(&state, "?tag=sea#DAY", 10).unwrap(),
        [page(6)]
    );
    assert!(
        tree.find_pages(&state, "folder-name-only", 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        tree.find_pages(&state, ".invalid", 2).unwrap(),
        [page(8), page(6)]
    );
    tree.move_to_parent(&state, folder(2), Some(folder(1)), None)
        .unwrap();
    assert_eq!(
        tree.find_pages(&state, "sea", 10).unwrap(),
        [page(6), page(1), page(9)]
    );
}

#[test]
fn opening_checks_precede_blank_query_and_zero_limit() {
    let state = model();
    let tree = fixture(&state);
    let mut neighbor = BookmarkFolders::new(&state, profile(2)).unwrap();
    neighbor
        .add_page(
            &state,
            page(8),
            None,
            "Neighbor".into(),
            "https://other.invalid/",
        )
        .unwrap();
    assert!(neighbor.find_pages(&state, "маяк", 10).unwrap().is_empty());
    assert!(tree.find_pages(&state, "Neighbor", 10).unwrap().is_empty());
    assert_eq!(
        tree.find_pages(&state.clone(), "аяк", 1).unwrap(),
        [page(8)]
    );
    for query in ["", " \t\u{2003} "] {
        assert!(tree.find_pages(&state, query, 10).unwrap().is_empty());
    }
    assert!(tree.find_pages(&state, "sea", 0).unwrap().is_empty());
    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: profile(1),
            name: "Test".into(),
        })
        .unwrap();
    for (other, expected) in [
        (model(), BookmarkFolderError::DifferentOpening),
        (private, BookmarkFolderError::PrivateProfile),
        (
            BrowserState::default(),
            BookmarkFolderError::ProfileNotFound,
        ),
    ] {
        assert_eq!(tree.find_pages(&other, "", 0), Err(expected));
        assert_eq!(tree.find_pages(&other, "sea", 1), Err(expected));
    }
}
