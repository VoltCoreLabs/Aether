use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    bookmark_folders::{
        BookmarkFolderError, BookmarkFolderId, BookmarkFolders, BookmarkId, BookmarkItem,
    },
};

fn profile(id: u64) -> ProfileId {
    ProfileId::new(id).unwrap()
}

fn folder(id: u64) -> BookmarkFolderId {
    BookmarkFolderId::new(id).unwrap()
}

fn page(id: u64) -> BookmarkId {
    BookmarkId::new(id).unwrap()
}

fn state() -> BrowserState {
    let mut state = BrowserState::default();
    for id in [profile(1), profile(2)] {
        state
            .dispatch(CreateProfile {
                id,
                name: "Fixture".into(),
            })
            .unwrap();
    }
    state
}

#[test]
fn items_keep_mixed_order_without_changing_the_folder_view_or_moved_subtree() {
    use BookmarkItem::{Folder, Page};
    let model = state();
    let mut tree = BookmarkFolders::new(&model, profile(1)).unwrap();
    tree.add_page(
        &model,
        page(1),
        None,
        " First ".into(),
        "https://one.invalid/",
    )
    .unwrap();
    tree.create(&model, folder(1), None, "Folder one".into())
        .unwrap();
    tree.add_page(
        &model,
        page(2),
        None,
        "Second".into(),
        "https://two.invalid/",
    )
    .unwrap();
    tree.create(&model, folder(2), None, "Folder two".into())
        .unwrap();
    tree.add_page(
        &model,
        page(3),
        Some(folder(1)),
        "Inside".into(),
        "http://three.invalid/",
    )
    .unwrap();
    tree.create(&model, folder(3), Some(folder(1)), "Nested".into())
        .unwrap();

    assert_eq!(
        tree.items(&model, None).unwrap(),
        [
            Page(page(1)),
            Folder(folder(1)),
            Page(page(2)),
            Folder(folder(2))
        ]
    );
    let first = tree.page(&model, page(1)).unwrap();
    assert_eq!(first.parent(), None);
    assert_eq!(first.title(), "First");
    assert_eq!(first.target(), "https://one.invalid/");

    tree.reorder(&model, folder(2), None, Some(folder(1)))
        .unwrap();
    assert_eq!(tree.children(&model, None).unwrap(), [folder(2), folder(1)]);
    assert_eq!(
        tree.items(&model, None).unwrap(),
        [
            Page(page(1)),
            Folder(folder(2)),
            Page(page(2)),
            Folder(folder(1))
        ]
    );

    tree.move_to_parent(&model, folder(1), None, Some(folder(2)))
        .unwrap();
    assert_eq!(tree.children(&model, None).unwrap(), [folder(2)]);
    assert_eq!(
        tree.items(&model, None).unwrap(),
        [Page(page(1)), Folder(folder(2)), Page(page(2))]
    );
    assert_eq!(
        tree.items(&model, Some(folder(2))).unwrap(),
        [Folder(folder(1))]
    );
    assert_eq!(
        tree.items(&model, Some(folder(1))).unwrap(),
        [Page(page(3)), Folder(folder(3))]
    );
    assert_eq!(
        tree.page(&model, page(3)).unwrap().parent(),
        Some(folder(1))
    );
    tree.move_to_parent(&model, folder(1), Some(folder(2)), None)
        .unwrap();
    assert_eq!(
        tree.items(&model, None).unwrap(),
        [
            Page(page(1)),
            Folder(folder(2)),
            Page(page(2)),
            Folder(folder(1))
        ]
    );
    tree.reorder(&model, folder(2), None, None).unwrap();
    assert_eq!(tree.children(&model, None).unwrap(), [folder(1), folder(2)]);
    assert_eq!(
        tree.items(&model, None).unwrap(),
        [
            Page(page(1)),
            Folder(folder(1)),
            Page(page(2)),
            Folder(folder(2))
        ]
    );
    assert_eq!(
        tree.items(&model, Some(folder(1))).unwrap(),
        [Page(page(3)), Folder(folder(3))]
    );
}

#[test]
fn canonical_target_is_unique_within_the_owned_tree_not_a_neighbor() {
    use BookmarkFolderError::{DuplicateId, DuplicateTarget};
    let model = state();
    let mut owner = BookmarkFolders::new(&model, profile(1)).unwrap();
    let mut neighbor = BookmarkFolders::new(&model, profile(2)).unwrap();
    let root = folder(1);
    owner.create(&model, root, None, "Folder".into()).unwrap();
    owner
        .add_page(
            &model,
            page(1),
            None,
            "Initial".into(),
            "HTTPS://EXAMPLE.invalid:443/guide?a=1#part",
        )
        .unwrap();
    assert_eq!(
        owner.page(&model, page(1)).unwrap().target(),
        "https://example.invalid/guide?a=1#part"
    );
    assert_eq!(
        owner.add_page(
            &model,
            page(2),
            Some(root),
            "Alias".into(),
            "https://example.invalid/guide?a=1#part"
        ),
        Err(DuplicateTarget)
    );
    assert_eq!(
        owner.add_page(
            &model,
            page(1),
            Some(root),
            "Reused ID".into(),
            "https://other.invalid/"
        ),
        Err(DuplicateId)
    );
    assert!(owner.items(&model, Some(root)).unwrap().is_empty());

    owner
        .add_page(
            &model,
            page(2),
            Some(root),
            "New fragment".into(),
            "https://example.invalid/guide?a=1#other",
        )
        .unwrap();
    owner
        .add_page(
            &model,
            page(3),
            Some(root),
            "New query".into(),
            "https://example.invalid/guide?a=2#part",
        )
        .unwrap();
    neighbor
        .add_page(
            &model,
            page(1),
            None,
            "Separate".into(),
            "https://example.invalid/guide?a=1#part",
        )
        .unwrap();
    assert_eq!(owner.page(&model, page(1)).unwrap().title(), "Initial");
    assert_eq!(neighbor.page(&model, page(1)).unwrap().title(), "Separate");
}

#[test]
fn invalid_and_stale_inputs_do_not_change_mixed_order_or_reserve_ids() {
    use BookmarkFolderError::{
        DifferentOpening, EmptyName, FolderNotFound, InvalidTarget, PageNotFound, PrivateProfile,
    };
    let model = state();
    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: profile(1),
            name: "Fixture".into(),
        })
        .unwrap();
    let mut tree = BookmarkFolders::new(&model, profile(1)).unwrap();
    tree.create(&model, folder(1), None, "Fixture".into())
        .unwrap();
    let original = tree.items(&model, None).unwrap().to_vec();
    for value in [
        "example.invalid/path",
        "https:example.invalid",
        "https:///example.invalid",
        "https://",
        "https://user@example.invalid/",
        "https://:secret@example.invalid/",
        "https://@example.invalid/",
        "https://exam\tple.invalid/",
        "file:///fixture.txt",
        "mailto:fixture@example.invalid",
    ] {
        assert_eq!(
            tree.add_page(&model, page(2), None, "Candidate".into(), value),
            Err(InvalidTarget),
            "{value:?}"
        );
    }
    assert_eq!(
        tree.add_page(
            &model,
            page(2),
            Some(folder(2)),
            "Missing".into(),
            "https://example.invalid/"
        ),
        Err(FolderNotFound)
    );
    assert_eq!(
        tree.add_page(
            &model,
            page(2),
            Some(folder(1)),
            " \t ".into(),
            "https://example.invalid/"
        ),
        Err(EmptyName)
    );
    assert_eq!(tree.items(&model, None).unwrap(), original);
    assert!(tree.items(&model, Some(folder(1))).unwrap().is_empty());
    assert!(matches!(tree.page(&model, page(2)), Err(PageNotFound)));

    for (other, error) in [(state(), DifferentOpening), (private, PrivateProfile)] {
        assert_eq!(
            tree.add_page(
                &other,
                page(2),
                None,
                "Invalid".into(),
                "https://example.invalid/"
            ),
            Err(error)
        );
        assert_eq!(tree.items(&other, None), Err(error));
        assert!(matches!(tree.page(&other, page(2)), Err(got) if got == error));
    }
    tree.add_page(
        &model.clone(),
        page(2),
        Some(folder(1)),
        "Valid".into(),
        "https://example.invalid/",
    )
    .unwrap();
    assert_eq!(tree.items(&model, None).unwrap(), original);
    assert_eq!(
        tree.items(&model, Some(folder(1))).unwrap(),
        [BookmarkItem::Page(page(2))]
    );
}
