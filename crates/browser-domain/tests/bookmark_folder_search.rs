use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    bookmark_folders::{BookmarkFolderError, BookmarkFolderId, BookmarkFolders},
};

fn profile(value: u64) -> ProfileId {
    ProfileId::new(value).unwrap()
}

fn folder(value: u64) -> BookmarkFolderId {
    BookmarkFolderId::new(value).unwrap()
}

fn model() -> BrowserState {
    let mut state = BrowserState::default();
    for id in [profile(1), profile(2)] {
        state
            .dispatch(CreateProfile {
                id,
                name: "Profile".into(),
            })
            .unwrap();
    }
    state
}

fn tree(state: &BrowserState, owner: ProfileId) -> BookmarkFolders {
    let mut tree = BookmarkFolders::new(state, owner).unwrap();
    for (id, parent, name) in [
        (8, None, "  Archive "),
        (3, None, "Archive"),
        (7, Some(8), "Work"),
        (1, Some(7), "\u{2003}Archive"),
        (6, Some(8), "Archive"),
        (9, Some(3), "My Archive"),
    ] {
        tree.create(state, folder(id), parent.map(folder), name.into())
            .unwrap();
    }
    tree
}

#[test]
fn exact_matches_include_duplicates_in_tree_order_after_reorder() {
    let state = model();
    let mut tree = tree(&state, profile(1));
    assert_eq!(
        tree.find_by_name(&state, " \tArchive\u{2003}").unwrap(),
        [folder(8), folder(1), folder(6), folder(3)]
    );
    tree.reorder(&state, folder(6), Some(folder(8)), Some(folder(7)))
        .unwrap();
    tree.reorder(&state, folder(3), None, Some(folder(8)))
        .unwrap();
    assert_eq!(
        tree.find_by_name(&state, "Archive").unwrap(),
        [folder(3), folder(8), folder(6), folder(1)]
    );
    assert_eq!(
        tree.find_by_name(&state, "My Archive").unwrap(),
        [folder(9)]
    );
    assert!(tree.find_by_name(&state, "archive").unwrap().is_empty());
    assert!(tree.find_by_name(&state, "Arch").unwrap().is_empty());
    assert_eq!(tree.children(&state, None).unwrap(), [folder(3), folder(8)]);
    assert_eq!(
        tree.children(&state, Some(folder(8))).unwrap(),
        [folder(6), folder(7)]
    );
}

#[test]
fn searches_are_scoped_to_the_regular_opening_and_not_just_the_number() {
    use BookmarkFolderError::{DifferentOpening, PrivateProfile};
    let state = model();
    let first = tree(&state, profile(1));
    let mut second = BookmarkFolders::new(&state, profile(2)).unwrap();
    second
        .create(&state, folder(1), None, "Separate".into())
        .unwrap();
    assert_eq!(
        first.find_by_name(&state.clone(), "Archive").unwrap(),
        [folder(8), folder(1), folder(6), folder(3)]
    );
    assert!(second.find_by_name(&state, "Archive").unwrap().is_empty());
    assert_eq!(
        second.find_by_name(&state, "Separate").unwrap(),
        [folder(1)]
    );
    assert_eq!(
        first.find_by_name(&model(), "Archive"),
        Err(DifferentOpening)
    );

    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: profile(1),
            name: "Profile".into(),
        })
        .unwrap();
    assert_eq!(first.find_by_name(&private, "Archive"), Err(PrivateProfile));
}

#[test]
fn a_blank_query_is_not_a_wildcard_and_an_empty_tree_matches_nothing() {
    let state = model();
    let tree = BookmarkFolders::new(&state, profile(1)).unwrap();
    assert!(tree.find_by_name(&state, "None").unwrap().is_empty());
    for name in ["", " \t\u{2003}"] {
        assert_eq!(
            tree.find_by_name(&state, name),
            Err(BookmarkFolderError::EmptyName)
        );
    }
}
