use std::{
    fmt::{self, Write},
    num::NonZeroU128,
};

use browser_storage::{SessionStore, WorkspaceCatalogEntry, WorkspaceSessionStore};
use tempfile::tempdir;

const OWNER: NonZeroU128 = NonZeroU128::new(0xc0ffee).unwrap();

// Bound the test itself: even a regression to derived Debug must not print
// the payload into the test output, or allocate an unbounded diagnostic.
#[derive(Default)]
struct Bounded(String);

impl Write for Bounded {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.0.len() + s.len() > 160 {
            return Err(fmt::Error);
        }
        self.0.push_str(s);
        Ok(())
    }
}

fn assert_metadata(value: &impl fmt::Debug, ty: &str, fields: &[(&str, usize)]) {
    let parts: Vec<_> = fields.iter().map(|(k, v)| format!("{k}: {v}")).collect();
    let mut compact = Bounded::default();
    write!(&mut compact, "{value:?}").expect("compact Debug exceeded the metadata budget");
    let mut pretty = Bounded::default();
    write!(&mut pretty, "{value:#?}").expect("pretty Debug exceeded the metadata budget");
    assert_eq!(compact.0, format!("{ty} {{ {} }}", parts.join(", ")));
    assert_eq!(
        pretty.0,
        format!("{ty} {{\n    {},\n}}", parts.join(",\n    "))
    );
}

#[test]
fn legacy_snapshot_debug_is_metadata_only_in_both_formats() {
    let dir = tempdir().unwrap();
    let mut store = SessionStore::create_new(dir.path(), OWNER).unwrap();
    let payload = vec![171; 64 * 1024];
    store.commit_latest(0, &payload).unwrap();
    let row = SessionStore::read_existing(dir.path(), OWNER)
        .unwrap()
        .unwrap();
    assert_metadata(
        &row,
        "SessionSnapshot",
        &[("revision", 1), ("payload_bytes", payload.len())],
    );
    assert!(row.payload() == payload);
}

#[test]
fn workspace_bundle_and_entries_never_format_the_catalog_or_opaque_bytes() {
    let dir = tempdir().unwrap();
    let mut store = WorkspaceSessionStore::create_new(dir.path(), OWNER).unwrap();
    let read = || WorkspaceSessionStore::read_existing(dir.path(), OWNER).unwrap();
    assert_metadata(
        &read(),
        "WorkspaceSession",
        &[
            ("workspace_count", 0),
            ("revision", 0),
            ("payload_bytes", 0),
        ],
    );
    let entries: Vec<_> = (1..=128)
        .map(|key| WorkspaceCatalogEntry {
            key: NonZeroU128::new(key).unwrap(),
            name: format!("synthetic private name {key}"),
        })
        .collect();
    let payload = vec![197; 64 * 1024];
    store.commit_bundle(0, &entries, &payload).unwrap();
    let bundle = read();
    assert_metadata(
        &bundle,
        "WorkspaceSession",
        &[
            ("workspace_count", 128),
            ("revision", 1),
            ("payload_bytes", payload.len()),
        ],
    );
    let entry = &bundle.catalog()[117];
    assert_metadata(
        entry,
        "WorkspaceCatalogEntry",
        &[("name_bytes", entries[117].name.len())],
    );
    assert!(bundle.catalog() == entries && bundle.high_water() == 128);
    assert!(bundle.snapshot().unwrap().payload() == payload);
}
