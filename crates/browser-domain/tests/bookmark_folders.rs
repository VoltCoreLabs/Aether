use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    bookmark_folders::{BookmarkFolderError, BookmarkFolderId, BookmarkFolders},
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn folder(n: u64) -> BookmarkFolderId {
    BookmarkFolderId::new(n).unwrap()
}

fn state() -> BrowserState {
    let mut state = BrowserState::default();
    for n in [1, 2] {
        state
            .dispatch(CreateProfile {
                id: profile(n),
                name: "Same".into(),
            })
            .unwrap();
    }
    state
        .dispatch(CreatePrivateProfile {
            id: profile(3),
            name: "Same".into(),
        })
        .unwrap();
    state
}

fn fixture(state: &BrowserState, owner: ProfileId) -> BookmarkFolders {
    let mut tree = BookmarkFolders::new(state, owner).unwrap();
    for (n, parent, name) in [
        (7, None, "  Recipes  "),
        (3, None, "Hardware"),
        (4, Some(7), "Pantry"),
        (2, Some(7), "Desserts"),
        (1, Some(4), "Spices"),
    ] {
        tree.create(state, folder(n), parent.map(folder), name.into())
            .unwrap();
    }
    tree
}

#[test]
fn nested_siblings_reorder_without_renaming_or_moving_descendants() {
    let state = state();
    let mut tree = fixture(&state, profile(1));
    assert_eq!(tree.children(&state, None).unwrap(), [folder(7), folder(3)]);
    assert_eq!(tree.folder(&state, folder(7)).unwrap().name(), "Recipes");
    let parent = Some(folder(7));
    assert_eq!(
        tree.children(&state, parent).unwrap(),
        [folder(4), folder(2)]
    );
    tree.reorder(&state, folder(2), parent, Some(folder(4)))
        .unwrap();
    assert_eq!(
        tree.children(&state, parent).unwrap(),
        [folder(2), folder(4)]
    );
    tree.reorder(&state, folder(2), parent, Some(folder(2)))
        .unwrap();
    assert_eq!(
        tree.children(&state, parent).unwrap(),
        [folder(2), folder(4)]
    );
    tree.reorder(&state, folder(2), parent, None).unwrap();
    assert_eq!(
        tree.children(&state, parent).unwrap(),
        [folder(4), folder(2)]
    );
    tree.reorder(&state, folder(7), None, None).unwrap();
    assert_eq!(tree.children(&state, None).unwrap(), [folder(3), folder(7)]);
    assert_eq!(tree.children(&state, Some(folder(4))).unwrap(), [folder(1)]);
    assert_eq!(
        tree.folder(&state, folder(1)).unwrap().parent(),
        Some(folder(4))
    );
    assert_eq!(tree.children(&state, Some(folder(1))).unwrap(), []);
}

#[test]
fn invalid_creates_and_reorders_leave_all_sibling_groups_unchanged() {
    use BookmarkFolderError::*;
    let state = state();
    let mut tree = fixture(&state, profile(1));
    for (n, parent, name, expected) in [
        (4, None, "Another folder", DuplicateId),
        (9, Some(9), "Missing parent", FolderNotFound),
        (9, Some(7), "  \t\u{2003}", EmptyName),
    ] {
        assert_eq!(
            tree.create(&state, folder(n), parent.map(folder), name.into()),
            Err(expected)
        );
    }
    for (n, parent, before, expected) in [
        (42, None, None, FolderNotFound),
        (3, None, Some(42), FolderNotFound),
        (7, None, Some(4), DifferentParent),
        (2, Some(4), None, DifferentParent),
    ] {
        assert_eq!(
            tree.reorder(&state, folder(n), parent.map(folder), before.map(folder)),
            Err(expected)
        );
    }
    assert_eq!(tree.children(&state, None).unwrap(), [folder(7), folder(3)]);
    assert_eq!(
        tree.children(&state, Some(folder(7))).unwrap(),
        [folder(4), folder(2)]
    );
    assert_eq!(tree.children(&state, Some(folder(4))).unwrap(), [folder(1)]);
    assert!(matches!(
        tree.folder(&state, folder(9)),
        Err(FolderNotFound)
    ));
    assert!(BookmarkFolderId::new(0).is_none());
}

#[test]
fn folder_ids_are_local_to_a_regular_profiles_specific_opening() {
    use BookmarkFolderError::*;
    let model = state();
    let independent = state();
    assert_eq!(model, independent);
    let mut first = fixture(&model, profile(1));
    let mut second = BookmarkFolders::new(&model, profile(2)).unwrap();
    second
        .create(&model, folder(7), None, "Different".into())
        .unwrap();
    assert_eq!(
        second.folder(&model, folder(7)).unwrap().name(),
        "Different"
    );
    assert_eq!(first.folder(&model, folder(7)).unwrap().name(), "Recipes");
    assert!(matches!(
        BookmarkFolders::new(&model, profile(3)),
        Err(PrivateProfile)
    ));
    assert!(matches!(
        BookmarkFolders::new(&model, profile(4)),
        Err(ProfileNotFound)
    ));
    assert!(matches!(
        first.folder(&independent, folder(7)),
        Err(DifferentOpening)
    ));
    assert_eq!(first.children(&independent, None), Err(DifferentOpening));
    assert_eq!(
        first.create(&independent, folder(9), None, "New".into()),
        Err(DifferentOpening)
    );
    assert_eq!(
        first.reorder(&independent, folder(7), None, None),
        Err(DifferentOpening)
    );

    let staged = model.clone();
    first.reorder(&staged, folder(7), None, None).unwrap();
    assert_eq!(
        first.children(&model, None).unwrap(),
        [folder(3), folder(7)]
    );
    assert_eq!(second.children(&model, None).unwrap(), [folder(7)]);
}

#[test]
fn moving_a_subtree_between_parents_preserves_ids_order_and_search() {
    let model = state();
    let mut tree = fixture(&model, profile(1));
    let old = Some(folder(7));
    let destination = Some(folder(3));
    let moving = folder(4);
    tree.create(&model, folder(8), destination, "Pantry".into())
        .unwrap();
    assert_eq!(
        tree.find_by_name(&model, "Pantry").unwrap(),
        [moving, folder(8)]
    );

    tree.move_to_parent(&model, moving, old, destination)
        .unwrap();
    assert_eq!(tree.children(&model, old).unwrap(), [folder(2)]);
    assert_eq!(
        tree.children(&model, destination).unwrap(),
        [folder(8), moving]
    );
    assert_eq!(tree.folder(&model, moving).unwrap().parent(), destination);
    assert_eq!(
        tree.find_by_name(&model, "Pantry").unwrap(),
        [folder(8), moving]
    );

    tree.move_to_parent(&model, moving, destination, None)
        .unwrap();
    assert_eq!(tree.children(&model, destination).unwrap(), [folder(8)]);
    assert_eq!(
        tree.children(&model, None).unwrap(),
        [folder(7), folder(3), moving]
    );
    assert_eq!(tree.folder(&model, moving).unwrap().parent(), None);

    tree.move_to_parent(&model, moving, None, old).unwrap();
    tree.move_to_parent(&model, folder(2), old, old).unwrap();
    assert_eq!(tree.children(&model, None).unwrap(), [folder(7), folder(3)]);
    assert_eq!(tree.children(&model, old).unwrap(), [folder(2), moving]);
    assert_eq!(tree.children(&model, Some(moving)).unwrap(), [folder(1)]);
    assert_eq!(
        tree.folder(&model, folder(1)).unwrap().parent(),
        Some(moving)
    );
    assert_eq!(tree.folder(&model, moving).unwrap().name(), "Pantry");
    assert_eq!(
        tree.find_by_name(&model, "Pantry").unwrap(),
        [moving, folder(8)]
    );
}

#[test]
fn an_invalid_parent_move_is_atomic_even_when_stale_input_looks_like_a_noop() {
    use BookmarkFolderError::*;
    let model = state();
    let mut tree = fixture(&model, profile(1));
    let snapshot = |tree: &BookmarkFolders| {
        let roots = tree.children(&model, None).unwrap().to_vec();
        let nodes = [7, 3, 4, 2, 1].map(|n| {
            let id = folder(n);
            let node = tree.folder(&model, id).unwrap();
            (
                node.parent(),
                node.name().to_owned(),
                tree.children(&model, Some(id)).unwrap().to_vec(),
            )
        });
        (roots, nodes)
    };
    let before = snapshot(&tree);
    for (n, expected_parent, new_parent, error) in [
        (4, Some(3), Some(3), DifferentParent),
        (4, Some(3), Some(99), DifferentParent),
        (7, None, Some(7), Cycle),
        (7, None, Some(1), Cycle),
        (4, Some(7), Some(99), FolderNotFound),
        (99, None, None, FolderNotFound),
    ] {
        assert_eq!(
            tree.move_to_parent(
                &model,
                folder(n),
                expected_parent.map(folder),
                new_parent.map(folder)
            ),
            Err(error)
        );
        assert_eq!(snapshot(&tree), before);
    }
}

#[test]
fn moving_a_folder_requires_the_original_regular_opening() {
    use BookmarkFolderError::*;
    let model = state();
    let independent = state();
    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: profile(1),
            name: "Same".into(),
        })
        .unwrap();
    let missing = BrowserState::default();
    let mut tree = fixture(&model, profile(1));
    let mut other = BookmarkFolders::new(&model, profile(2)).unwrap();
    other
        .create(&model, folder(4), None, "Other profile".into())
        .unwrap();
    let moving = folder(4);
    let from = Some(folder(7));
    let to = Some(folder(3));

    for (candidate, error) in [
        (&independent, DifferentOpening),
        (&private, PrivateProfile),
        (&missing, ProfileNotFound),
    ] {
        assert_eq!(tree.move_to_parent(candidate, moving, from, to), Err(error));
        assert_eq!(tree.folder(&model, moving).unwrap().parent(), from);
        assert_eq!(tree.children(&model, from).unwrap(), [moving, folder(2)]);
        assert!(tree.children(&model, to).unwrap().is_empty());
    }
    tree.move_to_parent(&model.clone(), moving, from, to)
        .unwrap();
    assert_eq!(tree.folder(&model, moving).unwrap().parent(), to);
    assert_eq!(other.children(&model, None).unwrap(), [moving]);
    assert_eq!(
        other.folder(&model, moving).unwrap().name(),
        "Other profile"
    );
}
