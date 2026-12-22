use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    bookmark_folders::{
        BookmarkExportError, BookmarkFolderError, BookmarkFolderId, BookmarkFolders, BookmarkId,
    },
};

fn profile(n: u64) -> ProfileId {
    ProfileId::new(n).unwrap()
}

fn folder(n: u64) -> BookmarkFolderId {
    BookmarkFolderId::new(n).unwrap()
}

fn bookmark(n: u64) -> BookmarkId {
    BookmarkId::new(n).unwrap()
}

fn state(private: bool) -> BrowserState {
    let mut state = BrowserState::default();
    state
        .dispatch(if private {
            CreatePrivateProfile {
                id: profile(1),
                name: "Fixture".into(),
            }
        } else {
            CreateProfile {
                id: profile(1),
                name: "Fixture".into(),
            }
        })
        .unwrap();
    state
}

fn one_page(state: &BrowserState, title: String) -> BookmarkFolders {
    let mut tree = BookmarkFolders::new(state, profile(1)).unwrap();
    tree.add_page(state, bookmark(1), None, title, "https://one.invalid/")
        .unwrap();
    tree
}

#[test]
fn golden_output_preserves_mixed_order_folders_and_escaped_utf8() {
    let model = state(false);
    let mut tree = one_page(&model, "Before".into());
    tree.create(&model, folder(3), None, "资料 & <Folder> 'q' \"".into())
        .unwrap();
    tree.add_page(
        &model,
        bookmark(2),
        Some(folder(3)),
        "Note &amp; <Sample> \"中\"".into(),
        "https://example.invalid/notes?one=%22&two=ok#frag",
    )
    .unwrap();
    tree.create(&model, folder(2), Some(folder(3)), "Empty".into())
        .unwrap();
    tree.add_page(
        &model,
        bookmark(3),
        None,
        "After".into(),
        "http://three.invalid/",
    )
    .unwrap();
    tree.create(&model, folder(1), None, "Last".into()).unwrap();
    let expected = concat!(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n",
        "<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n",
        "<TITLE>Bookmarks</TITLE>\n",
        "<H1>Bookmarks</H1>\n",
        "<DL><p>\n",
        "<DT><A HREF=\"https://one.invalid/\">Before</A>\n",
        "<DT><H3>资料 &amp; &lt;Folder&gt; &#39;q&#39; &quot;</H3>\n",
        "<DL><p>\n",
        "<DT><A HREF=\"https://example.invalid/notes?one=%22&amp;two=ok#frag\">Note &amp;amp; &lt;Sample&gt; &quot;中&quot;</A>\n",
        "<DT><H3>Empty</H3>\n",
        "<DL><p>\n",
        "</DL><p>\n",
        "</DL><p>\n",
        "<DT><A HREF=\"http://three.invalid/\">After</A>\n",
        "<DT><H3>Last</H3>\n",
        "<DL><p>\n",
        "</DL><p>\n",
        "</DL>\n",
    );
    assert_eq!(tree.export_netscape_html(&model).unwrap(), expected);
    assert_eq!(tree.export_netscape_html(&model.clone()).unwrap(), expected);

    tree.reorder(&model, folder(1), None, Some(folder(3)))
        .unwrap();
    tree.move_to_parent(&model, folder(2), Some(folder(3)), Some(folder(1)))
        .unwrap();
    let moved = tree.export_netscape_html(&model).unwrap();
    let in_order = [
        "Before</A>",
        "Last</H3>",
        "Empty</H3>",
        "After</A>",
        "&lt;Folder&gt;",
        "Note &amp;amp;",
    ]
    .map(|marker| moved.find(marker).unwrap());
    assert!(in_order.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn only_a_current_regular_opening_can_export_the_selected_tree() {
    use BookmarkExportError::Tree;
    let mut current = state(false);
    current
        .dispatch(CreateProfile {
            id: profile(2),
            name: "Neighbor".into(),
        })
        .unwrap();
    let own = one_page(&current, "Selected tree".into());
    let mut neighbor = BookmarkFolders::new(&current, profile(2)).unwrap();
    neighbor
        .add_page(
            &current,
            bookmark(1),
            None,
            "Neighbor only".into(),
            "https://one.invalid/",
        )
        .unwrap();
    assert!(
        own.export_netscape_html(&current)
            .unwrap()
            .contains("Selected tree")
    );
    assert!(
        !own.export_netscape_html(&current)
            .unwrap()
            .contains("Neighbor only")
    );
    assert!(
        neighbor
            .export_netscape_html(&current)
            .unwrap()
            .contains("Neighbor only")
    );

    for (wrong, error) in [
        (state(false), BookmarkFolderError::DifferentOpening),
        (state(true), BookmarkFolderError::PrivateProfile),
        (
            BrowserState::default(),
            BookmarkFolderError::ProfileNotFound,
        ),
    ] {
        assert_eq!(own.export_netscape_html(&wrong), Err(Tree(error)));
    }
}

#[test]
fn unsupported_controls_are_rejected_without_rewriting_the_labels() {
    let model = state(false);
    for label in [
        "Nul\0mark",
        "Line\nbreak",
        "Carriage\rreturn",
        "Tab\tmark",
        "Control\u{7f}mark",
    ] {
        let mut tree = one_page(&model, "Valid first page".into());
        tree.create(&model, folder(1), None, label.into()).unwrap();
        assert_eq!(
            tree.export_netscape_html(&model),
            Err(BookmarkExportError::NonPortableText)
        );
        assert_eq!(tree.folder(&model, folder(1)).unwrap().name(), label);

        let tree = one_page(&model, label.into());
        assert_eq!(
            tree.export_netscape_html(&model),
            Err(BookmarkExportError::NonPortableText)
        );
        assert_eq!(tree.page(&model, bookmark(1)).unwrap().title(), label);
    }
}

#[test]
fn escaped_output_limit_is_inclusive_and_refuses_the_entire_export() {
    const MAX_BYTES: usize = 8 * 1024 * 1024;
    let model = state(false);
    let minimal = one_page(&model, "a".into())
        .export_netscape_html(&model)
        .unwrap();
    let budget = MAX_BYTES - (minimal.len() - 1);
    // One ampersand expands to five ASCII bytes.
    let mut title = "&".repeat(budget / 5);
    title.push_str(&"x".repeat(budget % 5));
    let graph = one_page(&model, title.clone());
    assert_eq!(graph.export_netscape_html(&model).unwrap().len(), MAX_BYTES);
    title.push('x');
    let graph = one_page(&model, title);
    assert_eq!(
        graph.export_netscape_html(&model),
        Err(BookmarkExportError::SizeLimit)
    );
    assert_eq!(graph.items(&model, None).unwrap().len(), 1);
}

#[test]
fn folder_depth_has_a_precise_inclusive_limit() {
    let model = state(false);
    let mut tree = BookmarkFolders::new(&model, profile(1)).unwrap();
    let mut parent = None;
    for level in 1..=64 {
        let id = folder(level);
        tree.create(&model, id, parent, "Fixture".into()).unwrap();
        parent = Some(id);
    }
    let max = tree.export_netscape_html(&model).unwrap();
    assert_eq!(max.matches("<DT><H3>").count(), 64);
    tree.create(&model, folder(65), parent, "Too deep".into())
        .unwrap();
    assert_eq!(
        tree.export_netscape_html(&model),
        Err(BookmarkExportError::DepthLimit)
    );
}
