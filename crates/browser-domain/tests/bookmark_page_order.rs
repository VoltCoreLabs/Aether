use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    bookmark_folders::{
        BookmarkFolderError, BookmarkFolderId, BookmarkFolders, BookmarkId,
        BookmarkItem::{Folder, Page},
    },
};

fn profile() -> ProfileId {
    ProfileId::new(1).unwrap()
}
fn folder(n: u64) -> BookmarkFolderId {
    BookmarkFolderId::new(n).unwrap()
}
fn page(n: u64) -> BookmarkId {
    BookmarkId::new(n).unwrap()
}

fn model(private: bool) -> BrowserState {
    let mut state = BrowserState::default();
    let name = "Fixture".into();
    let id = profile();
    state
        .dispatch(if private {
            CreatePrivateProfile { id, name }
        } else {
            CreateProfile { id, name }
        })
        .unwrap();
    state
}

fn fixture(state: &BrowserState) -> BookmarkFolders {
    let mut tree = BookmarkFolders::new(state, profile()).unwrap();
    tree.add_page(state, page(1), None, "One".into(), "https://one.invalid/")
        .unwrap();
    tree.create(state, folder(1), None, "A".into()).unwrap();
    tree.add_page(state, page(2), None, "Two".into(), "https://two.invalid/")
        .unwrap();
    tree.create(state, folder(2), None, "B".into()).unwrap();
    tree.add_page(
        state,
        page(3),
        Some(folder(1)),
        "Three".into(),
        "https://three.invalid/",
    )
    .unwrap();
    tree.create(state, folder(3), Some(folder(1)), "Child".into())
        .unwrap();
    tree
}

#[test]
fn moves_before_mixed_sibling_or_to_end_without_reordering_folders() {
    let state = model(false);
    let mut tree = fixture(&state);
    tree.reorder_page(&state, page(2), None, Some(Page(page(1))))
        .unwrap();
    assert_eq!(
        tree.items(&state, None).unwrap(),
        [
            Page(page(2)),
            Page(page(1)),
            Folder(folder(1)),
            Folder(folder(2))
        ]
    );
    tree.reorder_page(&state, page(2), None, Some(Folder(folder(2))))
        .unwrap();
    assert_eq!(
        tree.items(&state, None).unwrap(),
        [
            Page(page(1)),
            Folder(folder(1)),
            Page(page(2)),
            Folder(folder(2))
        ]
    );
    tree.reorder_page(&state, page(1), None, None).unwrap();
    tree.reorder_page(&state, page(1), None, Some(Page(page(1))))
        .unwrap();
    assert_eq!(
        tree.items(&state, None).unwrap(),
        [
            Folder(folder(1)),
            Page(page(2)),
            Folder(folder(2)),
            Page(page(1))
        ]
    );
    assert_eq!(tree.children(&state, None).unwrap(), [folder(1), folder(2)]);
    tree.reorder_page(&state.clone(), page(3), Some(folder(1)), None)
        .unwrap();
    assert_eq!(
        tree.items(&state, Some(folder(1))).unwrap(),
        [Folder(folder(3)), Page(page(3))]
    );
    assert_eq!(
        tree.page(&state, page(3)).unwrap().parent(),
        Some(folder(1))
    );
    assert_eq!(
        tree.page(&state, page(1)).unwrap().target(),
        "https://one.invalid/"
    );
}

#[test]
fn invalid_source_anchor_parent_or_opening_changes_neither_list() {
    use BookmarkFolderError::{
        DifferentOpening, DifferentParent, FolderNotFound, PageNotFound, PrivateProfile,
    };
    let state = model(false);
    let mut tree = fixture(&state);
    let root = tree.items(&state, None).unwrap().to_vec();
    let nested = tree.items(&state, Some(folder(1))).unwrap().to_vec();
    for (id, parent, before, error) in [
        (page(99), None, None, PageNotFound),
        (page(3), None, None, DifferentParent),
        (
            page(3),
            Some(folder(2)),
            Some(Page(page(3))),
            DifferentParent,
        ),
        (page(1), None, Some(Page(page(3))), DifferentParent),
        (page(1), None, Some(Folder(folder(3))), DifferentParent),
        (page(1), None, Some(Page(page(99))), PageNotFound),
        (page(1), None, Some(Folder(folder(99))), FolderNotFound),
    ] {
        assert_eq!(tree.reorder_page(&state, id, parent, before), Err(error));
    }
    for (other, error) in [
        (model(false), DifferentOpening),
        (model(true), PrivateProfile),
    ] {
        assert_eq!(tree.reorder_page(&other, page(1), None, None), Err(error));
    }
    assert_eq!(tree.items(&state, None).unwrap(), root);
    assert_eq!(tree.items(&state, Some(folder(1))).unwrap(), nested);
}
