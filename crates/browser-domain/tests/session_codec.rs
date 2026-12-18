use std::num::NonZeroU128;

use browser_domain::{
    BrowserCommand::{
        ActivateTab, CloseTab, CreateFolder, CreatePrivateProfile, CreateProfile, CreateWorkspace,
        MoveWorkspace, OpenTab, OpenWindow, RemoveEmptyWorkspace, RenameWorkspace,
        SetFolderCollapsed, SetSplit, SetTabFolder,
    },
    BrowserError, BrowserState, FolderId, ProfileId, TabId, WindowId, WorkspaceId,
    profile_catalog::{ProfileBindings, ProfileCatalog},
    profile_storage_id::ProfileStorageId,
    session::{
        BoundLayoutError,
        codec::{CodecError, MAX_SESSION_V1_BYTES, WorkspaceAnchor, decode_session_v1},
    },
    split::{Axis, Split},
};

fn profile(id: u64) -> ProfileId {
    ProfileId::new(id).unwrap()
}
fn space(id: u64) -> WorkspaceId {
    WorkspaceId::new(id).unwrap()
}
fn anchor(id: u128) -> WorkspaceAnchor {
    WorkspaceAnchor::new(id).unwrap()
}
fn storage(id: u128) -> ProfileStorageId {
    ProfileStorageId::from_uuid_bits(id).unwrap()
}

fn bindings(state: &BrowserState, owner: ProfileId) -> ProfileBindings {
    ProfileCatalog::from_entries([(storage(42), "Fixture".into())])
        .unwrap()
        .bind_profiles(state, [(storage(42), owner)])
        .unwrap()
}

fn regular(owner: ProfileId) -> BrowserState {
    let mut state = BrowserState::default();
    state
        .dispatch(CreateProfile {
            id: owner,
            name: "Fixture".into(),
        })
        .unwrap();
    state
}

const GOLDEN_EMPTY: &[u8] = &[
    b'A', b'E', b'T', b'H', b'S', b'E', b'S', b'S', 1, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 42, 0, 0, 0, 0, 0, 0, 0, 0,
];

#[test]
fn golden_payload_preserves_an_empty_profile_without_live_ids() {
    let state = regular(profile(9));
    let bytes = state
        .encode_session_v1(&bindings(&state, profile(9)), profile(9))
        .unwrap();
    assert_eq!(bytes, GOLDEN_EMPTY);
    let decoded = decode_session_v1(GOLDEN_EMPTY, storage(42)).unwrap();
    assert_eq!(decoded.storage_id(), storage(42));
    assert!(decoded.workspaces().is_empty());
    assert!(decoded.windows().is_empty());
}

// Captured before catalog-derived encoding with this synthetic topology.
const GOLDEN_GRAPH: &[u8] = &[
    0x41, 0x45, 0x54, 0x48, 0x53, 0x45, 0x53, 0x53, 0x01, 0x00, 0xba, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2a, 0x03, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x6f, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0c, 0x00, 0x00, 0x00, 0xd0,
    0xa0, 0xd0, 0xb0, 0xd0, 0xb1, 0xd0, 0xbe, 0xd1, 0x82, 0xd0, 0xb0, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x03, 0x00, 0x00, 0x00, 0xe6, 0x9c, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xde, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x4d, 0x00, 0x00, 0x00, 0x00, 0x03,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x01, 0x25, 0x00, 0x00,
    0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
];

fn graph(offset: u64) -> (BrowserState, ProfileId) {
    let owner = profile(offset + 1);
    let [work, empty, other] = [1, 2, 3].map(|n| space(offset + n));
    let [first, second, third] = [1, 2, 3].map(|n| WindowId::new(offset + n).unwrap());
    let [a, b, c, closed, elsewhere] = [1, 2, 3, 4, 5].map(|n| TabId::new(offset + n).unwrap());
    let [parent, child] = [1, 2].map(|n| FolderId::new(offset + n).unwrap());
    let mut state = regular(owner);
    let catalog = bindings(&state, owner);
    for (id, name, key) in [
        (work, "Work", 111),
        (empty, "Empty", 222),
        (other, "Other", 333),
    ] {
        state
            .create_catalog_workspace(
                &catalog,
                owner,
                id,
                name.into(),
                (storage(42), NonZeroU128::new(key).unwrap()),
            )
            .unwrap();
    }
    for (id, workspace_id) in [(first, work), (second, other), (third, work)] {
        state
            .dispatch(OpenWindow {
                id,
                profile_id: owner,
                workspace_id,
            })
            .unwrap();
    }
    for id in [a, b, c, closed] {
        state
            .dispatch(OpenTab {
                id,
                window_id: first,
            })
            .unwrap();
    }
    state
        .dispatch(OpenTab {
            id: elsewhere,
            window_id: second,
        })
        .unwrap();
    for command in [
        CreateFolder {
            id: parent,
            profile_id: owner,
            workspace_id: work,
            parent: None,
            name: "Работа".into(),
        },
        CreateFolder {
            id: child,
            profile_id: owner,
            workspace_id: work,
            parent: Some(parent),
            name: "月".into(),
        },
        SetFolderCollapsed {
            id: parent,
            profile_id: owner,
            workspace_id: work,
            collapsed: true,
        },
        SetTabFolder {
            window_id: first,
            tab_id: a,
            folder_id: Some(child),
        },
        SetTabFolder {
            window_id: first,
            tab_id: closed,
            folder_id: Some(child),
        },
        CloseTab {
            window_id: first,
            tab_id: closed,
        },
        SetSplit {
            window_id: first,
            split: Split::new([a, b], Axis::Vertical, 37),
        },
        ActivateTab {
            window_id: first,
            tab_id: a,
        },
        ActivateTab {
            window_id: first,
            tab_id: c,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    (state, owner)
}

#[test]
fn canonical_payload_preserves_the_graph_without_reusing_runtime_numbers() {
    let (source, owner) = graph(0);
    let bytes = source
        .encode_session_v1(&bindings(&source, owner), owner)
        .unwrap();
    let (renumbered, new_owner) = graph(4000);
    let renamed = renumbered
        .encode_session_v1(&bindings(&renumbered, new_owner), new_owner)
        .unwrap();
    assert_eq!(bytes, GOLDEN_GRAPH);
    assert_eq!(bytes, renamed);

    let out = decode_session_v1(&bytes, storage(42)).unwrap();
    assert!(
        out.workspaces()
            .iter()
            .map(|w| w.anchor)
            .eq([anchor(111), anchor(222), anchor(333)])
    );
    let [work, empty, _] = out.workspaces() else {
        panic!("wrong workspace count")
    };
    assert!(empty.folders.is_empty());
    assert_eq!(work.folders[0].name, "Работа");
    assert!(work.folders[0].collapsed);
    assert_eq!(work.folders[0].parent, None);
    assert_eq!(
        (work.folders[1].name.as_str(), work.folders[1].parent),
        ("月", Some(0))
    );

    let [first, second, third] = out.windows() else {
        panic!("wrong window count")
    };
    assert_eq!(
        [
            first.workspace_index,
            second.workspace_index,
            third.workspace_index
        ],
        [0, 2, 0]
    );
    assert_eq!(first.tab_folders, [Some(1), None, None]);
    assert_eq!(first.closed_tab_folders, [Some(1)]);
    assert_eq!(first.mru, [2, 0, 1]);
    assert_eq!(first.active_tab(), Some(2));
    let pane = first.split.unwrap();
    assert_eq!(
        (pane.tabs, pane.axis, pane.first_percent),
        ([0, 1], Axis::Vertical, 37)
    );
    assert_eq!(second.active_tab(), Some(0));
    assert!(third.tab_folders.is_empty());
    assert_eq!(third.active_tab(), None);
}

#[test]
fn encoding_rejects_unanchored_workspace_and_unverified_bindings_before_capture() {
    let (mut source, owner) = graph(0);
    let known = bindings(&source, owner);
    let (independent, _) = graph(0);
    let stale = Err(CodecError::Binding(BoundLayoutError::UnverifiedBinding));
    assert_eq!(independent.encode_session_v1(&known, owner), stale);

    let mut private = BrowserState::default();
    private
        .dispatch(CreatePrivateProfile {
            id: owner,
            name: "Private fixture".into(),
        })
        .unwrap();
    assert_eq!(private.encode_session_v1(&known, owner), stale);

    let different_storage = storage(43);
    let wrong = ProfileCatalog::from_entries([(different_storage, "Other owner".into())])
        .unwrap()
        .bind_profiles(&source, [(different_storage, owner)])
        .unwrap();
    assert_eq!(
        source.encode_session_v1(&wrong, owner),
        Err(CodecError::Workspace(
            BrowserError::WorkspaceStorageMismatch
        ))
    );

    let legacy = space(99);
    source
        .dispatch(CreateWorkspace {
            id: legacy,
            profile_id: owner,
            name: "Legacy".into(),
        })
        .unwrap();
    let before = source.clone();
    assert_eq!(
        source.encode_session_v1(&known, owner),
        Err(CodecError::UnanchoredWorkspace(legacy))
    );
    assert_eq!(source, before);
}

#[test]
fn canonical_windows_follow_issued_anchors_after_rename_reorder_and_removal() {
    let (mut source, owner) = graph(0);
    let known = bindings(&source, owner);
    for command in [
        RenameWorkspace {
            id: space(1),
            profile_id: owner,
            name: "New name".into(),
        },
        MoveWorkspace {
            profile_id: owner,
            workspace_id: space(2),
            before: Some(space(1)),
        },
    ] {
        source.dispatch(command).unwrap();
    }
    let bytes = source.encode_session_v1(&known, owner).unwrap();
    let reordered = decode_session_v1(&bytes, storage(42)).unwrap();
    assert!(reordered.workspaces().iter().map(|w| w.anchor).eq([
        anchor(222),
        anchor(111),
        anchor(333)
    ]));
    assert!(
        reordered
            .windows()
            .iter()
            .map(|w| reordered.workspaces()[w.workspace_index].anchor)
            .eq([anchor(111), anchor(333), anchor(111)])
    );

    source
        .dispatch(RemoveEmptyWorkspace {
            profile_id: owner,
            workspace_id: space(2),
        })
        .unwrap();
    let bytes = source.encode_session_v1(&known, owner).unwrap();
    let without_retired = decode_session_v1(&bytes, storage(42)).unwrap();
    assert!(
        without_retired
            .workspaces()
            .iter()
            .map(|w| w.anchor)
            .eq([anchor(111), anchor(333)])
    );
    assert!(
        without_retired
            .windows()
            .iter()
            .map(|w| without_retired.workspaces()[w.workspace_index].anchor)
            .eq([anchor(111), anchor(333), anchor(111)])
    );
}

#[test]
fn rejects_truncation_trailing_unknown_versions_other_owners_and_length_budgets() {
    for len in 0..GOLDEN_EMPTY.len() {
        assert!(
            decode_session_v1(&GOLDEN_EMPTY[..len], storage(42)).is_err(),
            "prefix of size {len}"
        );
    }
    let mut bytes = GOLDEN_EMPTY.to_vec();
    bytes.push(0);
    assert_eq!(
        decode_session_v1(&bytes, storage(42)),
        Err(CodecError::InvalidLength)
    );
    assert_eq!(
        decode_session_v1(GOLDEN_EMPTY, storage(43)),
        Err(CodecError::WrongProfile)
    );
    bytes.pop();
    bytes[8] = 2;
    assert_eq!(
        decode_session_v1(&bytes, storage(42)),
        Err(CodecError::UnsupportedVersion)
    );
    bytes[8] = 1;
    bytes[30..34].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_session_v1(&bytes, storage(42)),
        Err(CodecError::LimitExceeded)
    );
    assert_eq!(
        decode_session_v1(&vec![0; MAX_SESSION_V1_BYTES + 1], storage(42)),
        Err(CodecError::LimitExceeded)
    );
}

#[test]
fn rejects_malformed_anchor_folder_and_cross_workspace_references() {
    let (state, owner) = graph(0);
    let payload = state
        .encode_session_v1(&bindings(&state, owner), owner)
        .unwrap();
    // First workspace key starts at 34; first folder starts at 54.
    let mut zero_anchor = payload.clone();
    zero_anchor[34..50].fill(0);
    assert_eq!(
        decode_session_v1(&zero_anchor, storage(42)),
        Err(CodecError::InvalidAnchors)
    );
    let mut duplicate_key = payload.clone();
    // Workspace 2 follows the first workspace's two folder records.
    duplicate_key[87..103].copy_from_slice(&payload[34..50]);
    assert_eq!(
        decode_session_v1(&duplicate_key, storage(42)),
        Err(CodecError::InvalidAnchors)
    );
    let mut forward_parent = payload.clone();
    forward_parent[54..58].copy_from_slice(&1_u32.to_le_bytes());
    assert_eq!(
        decode_session_v1(&forward_parent, storage(42)),
        Err(CodecError::InvalidReference)
    );
    let mut bad_flag = payload.clone();
    bad_flag[58] = 2;
    assert_eq!(
        decode_session_v1(&bad_flag, storage(42)),
        Err(CodecError::InvalidField)
    );
    let mut bad_utf8 = payload.clone();
    bad_utf8[63] = 0xff;
    assert_eq!(
        decode_session_v1(&bad_utf8, storage(42)),
        Err(CodecError::InvalidUtf8)
    );

    let mut bad_folder = payload;
    // Two folder records use (9 + 12) and (9 + 3) bytes. Then two empty
    // workspace records of 20 bytes each and a 4-byte window count.
    let first_workspace_field = 54 + 21 + 12 + 40 + 4;
    // Bind the first window with its folder placements to the empty workspace.
    bad_folder[first_workspace_field..first_workspace_field + 4]
        .copy_from_slice(&1_u32.to_le_bytes());
    assert_eq!(
        decode_session_v1(&bad_folder, storage(42)),
        Err(CodecError::InvalidReference)
    );
}

#[test]
fn rejects_bad_recency_closed_count_and_split_codes_in_own_window() {
    let (state, owner) = graph(0);
    let encoded = state
        .encode_session_v1(&bindings(&state, owner), owner)
        .unwrap();
    let first_window = 54 + 21 + 12 + 40 + 4;
    let mru = first_window + 12 + (3 + 1) * 4;
    let split = mru + 3 * 4;

    let mut closed = encoded.clone();
    closed[first_window + 8..first_window + 12].copy_from_slice(&21_u32.to_le_bytes());
    assert_eq!(
        decode_session_v1(&closed, storage(42)),
        Err(CodecError::LimitExceeded)
    );
    let mut duplicate_mru = encoded.clone();
    duplicate_mru[mru + 4..mru + 8].copy_from_slice(&2_u32.to_le_bytes());
    assert_eq!(
        decode_session_v1(&duplicate_mru, storage(42)),
        Err(CodecError::InvalidReference)
    );
    let mut unknown_axis = encoded.clone();
    unknown_axis[split + 1] = 2;
    assert_eq!(
        decode_session_v1(&unknown_axis, storage(42)),
        Err(CodecError::InvalidField)
    );
    let mut impossible_ratio = encoded.clone();
    impossible_ratio[split + 2] = 100;
    assert_eq!(
        decode_session_v1(&impossible_ratio, storage(42)),
        Err(CodecError::InvalidField)
    );
    let mut closed_pane = encoded;
    closed_pane[split + 3..split + 7].copy_from_slice(&3_u32.to_le_bytes());
    assert_eq!(
        decode_session_v1(&closed_pane, storage(42)),
        Err(CodecError::InvalidReference)
    );
}

#[test]
fn aggregate_tab_budget_applies_even_when_each_window_is_valid_and_payload_is_small() {
    let mut bytes = GOLDEN_EMPTY[..30].to_vec();
    bytes.extend(1_u32.to_le_bytes()); // workspace count
    bytes.extend(111_u128.to_be_bytes()); // durable anchor
    bytes.extend(0_u32.to_le_bytes()); // no folders
    bytes.extend(9_u32.to_le_bytes()); // windows
    for _ in 0..9 {
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(4096_u32.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        for _ in 0..4096 {
            bytes.extend(0_u32.to_le_bytes()); // no folder placement
        }
        for position in 0_u32..4096 {
            bytes.extend(position.to_le_bytes());
        }
        bytes.push(0); // no split
    }
    let body_len = u32::try_from(bytes.len() - 30).unwrap();
    bytes[10..14].copy_from_slice(&body_len.to_le_bytes());
    assert!(bytes.len() < MAX_SESSION_V1_BYTES);
    assert_eq!(
        decode_session_v1(&bytes, storage(42)),
        Err(CodecError::LimitExceeded)
    );
}

#[test]
fn encoder_rejects_over_budget_folder_labels_instead_of_truncating() {
    let (mut state, owner) = graph(0);
    state
        .dispatch(CreateFolder {
            id: FolderId::new(3).unwrap(),
            profile_id: owner,
            workspace_id: space(1),
            parent: None,
            name: "x".repeat(4097),
        })
        .unwrap();
    let original = state.clone();
    assert_eq!(
        state.encode_session_v1(&bindings(&state, owner), owner),
        Err(CodecError::LimitExceeded)
    );
    assert_eq!(state, original);
}
