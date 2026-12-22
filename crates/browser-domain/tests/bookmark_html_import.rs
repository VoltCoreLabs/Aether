use browser_domain::{
    BrowserCommand::{CreatePrivateProfile, CreateProfile},
    BrowserState, ProfileId,
    bookmark_folders::{
        BookmarkFolderError, BookmarkFolders, BookmarkImportError as Error, BookmarkItem,
    },
};
fn owner() -> ProfileId {
    ProfileId::new(1).unwrap()
}
fn model(private: bool) -> BrowserState {
    let mut m = BrowserState::default();
    let name = "Fixture".to_string();
    m.dispatch(if private {
        CreatePrivateProfile { id: owner(), name }
    } else {
        CreateProfile { id: owner(), name }
    })
    .unwrap();
    m
}
const DOC: &str = "<!DOCTYPE NETSCAPE-Bookmark-file-1>";
fn import(m: &BrowserState, html: &str) -> Result<BookmarkFolders, Error> {
    BookmarkFolders::import_netscape_html(m, owner(), html)
}
fn doc(body: &str) -> String {
    format!("{DOC}<DL><p>{body}</DL><p>")
}
#[test]
fn accepts_utf8_browser_export_and_roundtrips_the_existing_exporter() {
    let m = model(false);
    let html = format!(
        "\u{feff}{DOC}\n<!-- auto-generated -->\r\n{}",
        concat!(
            "<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">",
            "<title>Bookmarks</title><h1>Bookmarks</h1><DL><p>",
            "<dt><a add_date='1' href='https://ONE.example/?a=1&amp;b=2#x'>A &amp;amp; B</a></dt>",
            "<DT><H3 PERSONAL_TOOLBAR_FOLDER=\"true\" ADD_DATE='2'>Работа &amp; дом</H3>",
            "<dl><p><dt><a href='http://two.example/' ICON='data:image/png;base64,AA=='>二 &#x2605;</a>",
            "<dt><h3>Empty</h3><dl><p></dl><p></dl><p>",
            "<DT><A HREF='https://three.example/'>Three</A></DL><p>"
        )
    );
    let tree = import(&m, &html).unwrap();
    let [
        BookmarkItem::Page(a),
        BookmarkItem::Folder(f),
        BookmarkItem::Page(c),
    ] = tree.items(&m, None).unwrap()
    else {
        panic!("wrong root order")
    };
    assert_eq!(tree.page(&m, *a).unwrap().title(), "A &amp; B");
    assert_eq!(
        tree.page(&m, *a).unwrap().target(),
        "https://one.example/?a=1&b=2#x"
    );
    assert_eq!(tree.folder(&m, *f).unwrap().name(), "Работа & дом");
    let [BookmarkItem::Page(b), BookmarkItem::Folder(empty)] = tree.items(&m, Some(*f)).unwrap()
    else {
        panic!("wrong folder order")
    };
    assert_eq!(tree.page(&m, *b).unwrap().title(), "二 ★");
    assert_eq!(tree.page(&m, *c).unwrap().title(), "Three");
    assert!(tree.items(&m, Some(*empty)).unwrap().is_empty());
    let saved = tree.export_netscape_html(&m).unwrap();
    assert!(!saved.contains("data:image"));
    assert_eq!(
        import(&m, &saved)
            .unwrap()
            .export_netscape_html(&m)
            .unwrap(),
        saved
    );
}
#[test]
fn private_missing_and_replayed_models_never_own_the_result() {
    assert_eq!(
        import(&model(true), &doc("")).err(),
        Some(Error::Tree(BookmarkFolderError::PrivateProfile))
    );
    assert_eq!(
        import(&BrowserState::default(), &doc("")).err(),
        Some(Error::Tree(BookmarkFolderError::ProfileNotFound))
    );
    let m = model(false);
    let tree = import(&m, &doc("")).unwrap();
    assert!(tree.items(&m.clone(), None).unwrap().is_empty());
    assert_eq!(
        tree.items(&model(false), None).err(),
        Some(BookmarkFolderError::DifferentOpening)
    );
}
#[test]
fn invalid_late_item_returns_no_tree_and_preserves_a_previous_import() {
    let m = model(false);
    let body = "<dt><a href='https://one.example'>One</a>";
    let original = import(&m, &doc(body)).unwrap();
    let saved = original.export_netscape_html(&m).unwrap();
    for (tail, expected) in [
        (
            "<dt><a href='HTTPS://ONE.EXAMPLE:443/'>Other</a>",
            Error::Tree(BookmarkFolderError::DuplicateTarget),
        ),
        (
            "<dt><a href='file:///not-a-bookmark'>Other</a>",
            Error::Tree(BookmarkFolderError::InvalidTarget),
        ),
        (
            "<dt><a href='https://name@two.example/'>Other</a>",
            Error::Tree(BookmarkFolderError::InvalidTarget),
        ),
        ("<dt><h3>Missing list</h3>", Error::InvalidDocument),
        (
            "<dt><a href='https://two.example/'>No end",
            Error::InvalidDocument,
        ),
        ("<table></table>", Error::InvalidDocument),
        ("<dt><a>Missing target</a>", Error::InvalidDocument),
    ] {
        assert_eq!(
            import(&m, &doc(&format!("{body}{tail}"))).err(),
            Some(expected)
        );
    }
    assert_eq!(original.export_netscape_html(&m).unwrap(), saved);
    assert_eq!(import(&m, "<dl></dl>").err(), Some(Error::InvalidDocument));
}
#[test]
fn bounds_bytes_depth_fields_and_items_without_partial_output() {
    let m = model(false);
    let nested = |n| {
        doc(&format!(
            "{}{}",
            "<DT><H3>a</H3><DL>".repeat(n),
            "</DL>".repeat(n)
        ))
    };
    assert!(import(&m, &nested(64)).is_ok());
    assert_eq!(import(&m, &nested(65)).err(), Some(Error::Limit));
    assert_eq!(
        import(&m, &" ".repeat(8 * 1024 * 1024 + 1)).err(),
        Some(Error::Limit)
    );
    assert_eq!(
        import(
            &m,
            &doc(&format!(
                "<dt><a href='https://one.example/' icon='{}'>x</a>",
                "x".repeat(65537)
            ))
        )
        .err(),
        Some(Error::Limit)
    );
    assert_eq!(
        import(&m, &doc(&"<dt><h3>a</h3><dl></dl>".repeat(32_769))).err(),
        Some(Error::Limit)
    );
}

#[test]
fn accepts_text_crossing_input_chunks_and_bounds_ignored_metadata() {
    let m = model(false);
    let title = "界".repeat(7_000);
    let tree = import(
        &m,
        &doc(&format!("<dt><a href='https://one.example/'>{title}</a>")),
    )
    .unwrap();
    let [BookmarkItem::Page(id)] = tree.items(&m, None).unwrap() else {
        panic!("missing page")
    };
    assert_eq!(tree.page(&m, *id).unwrap().title(), title);
    let attrs = (0..65).map(|i| format!(" a{i}='meta'")).collect::<String>();
    assert_eq!(
        import(&m, &doc(&format!("<dt><h3{attrs}>Folder</h3><dl></dl>"))).err(),
        Some(Error::Limit)
    );
    assert_eq!(
        import(&m, &doc(&"<p>".repeat(512 * 1024))).err(),
        Some(Error::Limit)
    );
}
