//! Bounded P05.2 session payload v1. It is not a profile or a restore permit.
//!
//! Header: eight magic bytes, LE u16 version, LE u32 body length, 16-byte
//! persistent profile UUID. The body is a workspace list followed by a window
//! list. A workspace holds an externally managed 16-byte key and preorder
//! folder records. A window references a workspace position and holds open and
//! recently closed placement lists, an open-tab MRU permutation, and an
//! optional pair of open-tab positions. All counts/positions are LE u32.
//! An optional folder position is zero for absent, otherwise position plus one.
//! The UUIDs/keys use conventional big-endian byte order. No model/runtime IDs,
//! storage revision, views, page state, or native focus are encoded.

use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU128,
};

use super::{BoundLayoutError, ProfileLayout};
use crate::{
    BrowserError, BrowserState, ProfileId, WorkspaceId, profile_catalog::ProfileBindings,
    profile_storage_id::ProfileStorageId, split::Axis,
};

pub const MAX_SESSION_V1_BYTES: usize = 8 * 1024 * 1024;

// Resource ceilings for the codec, not browser UI limits. In addition to
// checking wire lengths, cap each allocation and the aggregate decoded graph.
const MAX_WORKSPACES: usize = 128;
const MAX_WINDOWS: usize = 256;
const MAX_FOLDERS_PER_WORKSPACE: usize = 1024;
const MAX_FOLDERS: usize = 16_384;
const MAX_OPEN_PER_WINDOW: usize = 4096;
const MAX_TAB_ENTRIES: usize = 32_768;
const MAX_NAME_BYTES: usize = 4096;
const MAX_ALL_NAME_BYTES: usize = 4 * 1024 * 1024;
const MAX_CLOSED: usize = crate::RECENTLY_CLOSED_LIMIT;

const MAGIC: &[u8; 8] = b"AETHSESS";
const VERSION: u16 = 1;
const HEADER_BYTES: usize = 30;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WorkspaceAnchor(NonZeroU128);

impl WorkspaceAnchor {
    /// An externally managed durable key within one profile, never a live
    /// workspace ID. The codec does not generate or assign these keys.
    pub const fn new(bits: u128) -> Option<Self> {
        match NonZeroU128::new(bits) {
            Some(bits) => Some(Self(bits)),
            None => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodecError {
    Binding(BoundLayoutError),
    Workspace(BrowserError),
    UnanchoredWorkspace(WorkspaceId),
    InvalidAnchors,
    InvalidHeader,
    UnsupportedVersion,
    WrongProfile,
    InvalidLength,
    LimitExceeded,
    InvalidField,
    InvalidReference,
    InvalidUtf8,
}

/// Fully validated wire data for inspection; this does not authorize using
/// the supplied UUID or mapping the workspace anchors in any live profile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionV1 {
    storage_id: ProfileStorageId,
    workspaces: Vec<WorkspaceV1>,
    windows: Vec<WindowV1>,
}

impl SessionV1 {
    pub fn storage_id(&self) -> ProfileStorageId {
        self.storage_id
    }

    pub fn workspaces(&self) -> &[WorkspaceV1] {
        &self.workspaces
    }

    pub fn windows(&self) -> &[WindowV1] {
        &self.windows
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceV1 {
    pub anchor: WorkspaceAnchor,
    pub folders: Vec<FolderV1>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderV1 {
    /// Position in the same workspace's folder list.
    pub parent: Option<usize>,
    pub collapsed: bool,
    pub name: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WindowV1 {
    pub workspace_index: usize,
    /// Open tabs in strip order; placements index this window's workspace.
    pub tab_folders: Vec<Option<usize>>,
    /// Most recently closed first, independent of the open positions.
    pub closed_tab_folders: Vec<Option<usize>>,
    /// Open-tab positions from most to least recent.
    pub mru: Vec<usize>,
    pub split: Option<SplitV1>,
}

impl WindowV1 {
    pub fn active_tab(&self) -> Option<usize> {
        self.mru.first().copied()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SplitV1 {
    pub tabs: [usize; 2],
    pub axis: Axis,
    pub first_percent: u8,
}

type Anchors = HashMap<WorkspaceId, WorkspaceAnchor>;

/// Resolve live catalog keys and check model counts and names before making
/// an owned layout copy. The binding and its storage owner are already
/// checked by the caller.
pub(super) fn preflight(
    state: &BrowserState,
    bindings: &ProfileBindings,
    profile_id: ProfileId,
    storage_id: ProfileStorageId,
) -> Result<Anchors, CodecError> {
    let spaces = state
        .profile(profile_id)
        .ok_or(CodecError::InvalidAnchors)?
        .workspace_ids();
    if spaces.len() > MAX_WORKSPACES {
        return Err(CodecError::LimitExceeded);
    }
    let mut anchors = HashMap::with_capacity(spaces.len());
    let mut unique = HashSet::with_capacity(spaces.len());
    for &id in spaces {
        let (owner, key) = state
            .workspace_catalog_anchor(bindings, profile_id, id)
            .map_err(CodecError::Workspace)?
            .ok_or(CodecError::UnanchoredWorkspace(id))?;
        if owner != storage_id {
            return Err(CodecError::Workspace(
                BrowserError::WorkspaceStorageMismatch,
            ));
        }
        let anchor = WorkspaceAnchor(key);
        if anchors.insert(id, anchor).is_some() || !unique.insert(anchor) {
            return Err(CodecError::InvalidAnchors);
        }
    }

    let mut limits = Limits::default();
    let mut counts: HashMap<_, _> = spaces.iter().map(|&id| (id, 0)).collect();
    for folder in state.folders.values() {
        if let Some(count) = counts.get_mut(&folder.workspace_id()) {
            add(count, 1, MAX_FOLDERS_PER_WORKSPACE)?;
            add(&mut limits.folders, 1, MAX_FOLDERS)?;
            limits.name(folder.name().len())?;
        }
    }
    let mut windows = 0;
    for window in state
        .windows
        .values()
        .filter(|window| window.profile_id() == profile_id)
    {
        add(&mut windows, 1, MAX_WINDOWS)?;
        limits.window(window.tabs().len(), window.recently_closed().len())?;
    }
    Ok(anchors)
}

pub(super) fn encode_layout(
    layout: &ProfileLayout,
    storage_id: ProfileStorageId,
    anchors: &Anchors,
) -> Result<Vec<u8>, CodecError> {
    let mut out = Writer::default();
    out.write(MAGIC)?;
    out.write(&VERSION.to_le_bytes())?;
    out.index(0)?; // fill in the body length once all bounded writes succeeded
    out.write(&storage_id.uuid_bits().to_be_bytes())?;

    out.index(layout.workspace_ids.len())?;
    let mut workspace_positions = HashMap::with_capacity(layout.workspace_ids.len());
    let mut all_folders = Vec::with_capacity(layout.workspace_ids.len());
    for (position, workspace) in layout.workspace_ids.iter().copied().enumerate() {
        workspace_positions.insert(workspace, position);
        let anchor = anchors.get(&workspace).ok_or(CodecError::InvalidAnchors)?;
        out.write(&anchor.0.get().to_be_bytes())?;
        let folders = layout.folders.entries(workspace);
        out.index(folders.len())?;
        let mut positions = HashMap::with_capacity(folders.len());
        for (position, (id, parent, name, collapsed)) in folders.enumerate() {
            out.optional(
                parent
                    .map(|id| {
                        positions
                            .get(&id)
                            .copied()
                            .ok_or(CodecError::InvalidReference)
                    })
                    .transpose()?,
            )?;
            out.byte(u8::from(collapsed))?;
            out.index(name.len())?;
            out.write(name.as_bytes())?;
            positions.insert(id, position);
        }
        all_folders.push(positions);
    }

    out.index(layout.windows.len())?;
    for window in &layout.windows {
        window
            .validate_tab_recency()
            .map_err(|_| CodecError::InvalidReference)?;
        let &workspace = workspace_positions
            .get(&window.workspace_id)
            .ok_or(CodecError::InvalidReference)?;
        out.index(workspace)?;
        out.index(window.tabs.len())?;
        out.index(window.recently_closed.len())?;
        let assigned = layout.tab_folders.get(&window.id);
        for tab in window.tabs.iter().chain(&window.recently_closed) {
            let placement = assigned
                .and_then(|map| map.get(tab))
                .map(|id| {
                    all_folders[workspace]
                        .get(id)
                        .copied()
                        .ok_or(CodecError::InvalidReference)
                })
                .transpose()?;
            out.optional(placement)?;
        }
        let tab_positions: HashMap<_, _> = window
            .tabs
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, i))
            .collect();
        let pos = |id| {
            tab_positions
                .get(&id)
                .copied()
                .ok_or(CodecError::InvalidReference)
        };
        for id in &window.tab_recency {
            out.index(pos(*id)?)?;
        }
        if let Some(split) = layout.splits.get(&window.id) {
            out.byte(1)?;
            out.byte(match split.axis() {
                Axis::Horizontal => 0,
                Axis::Vertical => 1,
            })?;
            out.byte(split.first_percent())?;
            for id in split.tabs() {
                out.index(pos(id)?)?;
            }
        } else {
            out.byte(0)?;
        }
    }
    let body_len =
        u32::try_from(out.0.len() - HEADER_BYTES).map_err(|_| CodecError::LimitExceeded)?;
    out.0[10..14].copy_from_slice(&body_len.to_le_bytes());
    Ok(out.0)
}

/// Check an untrusted payload in memory. The expected UUID is a comparison,
/// not verification of a live opening, and the result cannot restore a model.
pub fn decode_session_v1(
    bytes: &[u8],
    expected: ProfileStorageId,
) -> Result<SessionV1, CodecError> {
    if bytes.len() > MAX_SESSION_V1_BYTES {
        return Err(CodecError::LimitExceeded);
    }
    let mut read = Reader(bytes);
    if read.take(MAGIC.len())? != MAGIC {
        return Err(CodecError::InvalidHeader);
    }
    if u16::from_le_bytes(read.fixed()?) != VERSION {
        return Err(CodecError::UnsupportedVersion);
    }
    let length = read.index()?;
    let storage_id = ProfileStorageId::from_uuid_bits(u128::from_be_bytes(read.fixed()?))
        .ok_or(CodecError::InvalidHeader)?;
    if storage_id != expected {
        return Err(CodecError::WrongProfile);
    }
    if read.0.len() != length {
        return Err(CodecError::InvalidLength);
    }

    let mut limits = Limits::default();
    let workspace_count = read.count(MAX_WORKSPACES, 20)?;
    let mut workspaces = Vec::with_capacity(workspace_count);
    let mut anchors = HashSet::with_capacity(workspace_count);
    for _ in 0..workspace_count {
        let anchor = WorkspaceAnchor::new(u128::from_be_bytes(read.fixed()?))
            .ok_or(CodecError::InvalidAnchors)?;
        if !anchors.insert(anchor) {
            return Err(CodecError::InvalidAnchors);
        }
        let count = read.count(MAX_FOLDERS_PER_WORKSPACE, 10)?;
        add(&mut limits.folders, count, MAX_FOLDERS)?;
        let mut folders = Vec::with_capacity(count);
        let mut path = Vec::new();
        for position in 0..count {
            let parent = read.optional(position)?;
            if let Some(parent) = parent {
                while path.last().copied() != Some(parent) {
                    path.pop().ok_or(CodecError::InvalidReference)?;
                }
            } else {
                path.clear();
            }
            path.push(position);
            let collapsed = read.flag()?;
            let length = read.index()?;
            limits.name(length)?;
            let name =
                std::str::from_utf8(read.take(length)?).map_err(|_| CodecError::InvalidUtf8)?;
            if name.is_empty() || name.trim() != name {
                return Err(CodecError::InvalidField);
            }
            folders.push(FolderV1 {
                parent,
                collapsed,
                name: name.into(),
            });
        }
        workspaces.push(WorkspaceV1 { anchor, folders });
    }

    let window_count = read.count(MAX_WINDOWS, 13)?;
    let mut windows = Vec::with_capacity(window_count);
    for _ in 0..window_count {
        windows.push(read_window(&mut read, &workspaces, &mut limits)?);
    }
    if !read.0.is_empty() {
        return Err(CodecError::InvalidLength);
    }
    Ok(SessionV1 {
        storage_id,
        workspaces,
        windows,
    })
}

fn read_window(
    read: &mut Reader<'_>,
    workspaces: &[WorkspaceV1],
    limits: &mut Limits,
) -> Result<WindowV1, CodecError> {
    let workspace_index = read.index()?;
    let folders = workspaces
        .get(workspace_index)
        .ok_or(CodecError::InvalidReference)?
        .folders
        .len();
    let open = read.index()?;
    let closed = read.index()?;
    limits.window(open, closed)?;
    // Each open entry has a placement and an MRU position; each closed
    // entry only has a placement. A split tag is mandatory even if absent.
    let min = open
        .checked_mul(2)
        .and_then(|n| n.checked_add(closed))
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_add(1))
        .ok_or(CodecError::LimitExceeded)?;
    read.require(min)?;
    let tab_folders = (0..open)
        .map(|_| read.optional(folders))
        .collect::<Result<Vec<_>, _>>()?;
    let closed_tab_folders = (0..closed)
        .map(|_| read.optional(folders))
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = vec![false; open];
    let mut mru = Vec::with_capacity(open);
    for _ in 0..open {
        let position = read.index()?;
        if std::mem::replace(
            seen.get_mut(position).ok_or(CodecError::InvalidReference)?,
            true,
        ) {
            return Err(CodecError::InvalidReference);
        }
        mru.push(position);
    }
    let split = if read.flag()? {
        let axis = match read.byte()? {
            0 => Axis::Horizontal,
            1 => Axis::Vertical,
            _ => return Err(CodecError::InvalidField),
        };
        let first_percent = read.byte()?;
        if !(1..100).contains(&first_percent) {
            return Err(CodecError::InvalidField);
        }
        let tabs = [read.index()?, read.index()?];
        if tabs[0] == tabs[1] || tabs.iter().any(|&index| index >= open) {
            return Err(CodecError::InvalidReference);
        }
        Some(SplitV1 {
            tabs,
            axis,
            first_percent,
        })
    } else {
        None
    };
    Ok(WindowV1 {
        workspace_index,
        tab_folders,
        closed_tab_folders,
        mru,
        split,
    })
}

#[derive(Default)]
struct Limits {
    tabs: usize,
    folders: usize,
    names: usize,
}

impl Limits {
    fn name(&mut self, length: usize) -> Result<(), CodecError> {
        if length > MAX_NAME_BYTES {
            return Err(CodecError::LimitExceeded);
        }
        add(&mut self.names, length, MAX_ALL_NAME_BYTES)
    }

    fn window(&mut self, open: usize, closed: usize) -> Result<(), CodecError> {
        if open > MAX_OPEN_PER_WINDOW || closed > MAX_CLOSED {
            return Err(CodecError::LimitExceeded);
        }
        add(&mut self.tabs, open + closed, MAX_TAB_ENTRIES)
    }
}

fn add(total: &mut usize, value: usize, max: usize) -> Result<(), CodecError> {
    let next = total.checked_add(value).ok_or(CodecError::LimitExceeded)?;
    if next > max {
        return Err(CodecError::LimitExceeded);
    }
    *total = next;
    Ok(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn require(&self, n: usize) -> Result<(), CodecError> {
        if n > self.0.len() {
            return Err(CodecError::InvalidLength);
        }
        Ok(())
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], CodecError> {
        let (item, rest) = self
            .0
            .split_at_checked(n)
            .ok_or(CodecError::InvalidLength)?;
        self.0 = rest;
        Ok(item)
    }

    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], CodecError> {
        let mut data = [0; N];
        data.copy_from_slice(self.take(N)?);
        Ok(data)
    }

    fn index(&mut self) -> Result<usize, CodecError> {
        usize::try_from(u32::from_le_bytes(self.fixed()?)).map_err(|_| CodecError::LimitExceeded)
    }

    fn count(&mut self, max: usize, min_size: usize) -> Result<usize, CodecError> {
        let count = self.index()?;
        if count > max {
            return Err(CodecError::LimitExceeded);
        }
        self.require(
            count
                .checked_mul(min_size)
                .ok_or(CodecError::LimitExceeded)?,
        )?;
        Ok(count)
    }

    fn byte(&mut self) -> Result<u8, CodecError> {
        Ok(self.fixed::<1>()?[0])
    }

    fn flag(&mut self) -> Result<bool, CodecError> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CodecError::InvalidField),
        }
    }

    fn optional(&mut self, count: usize) -> Result<Option<usize>, CodecError> {
        match self.index()?.checked_sub(1) {
            Some(index) if index >= count => Err(CodecError::InvalidReference),
            index => Ok(index),
        }
    }
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn write(&mut self, bytes: &[u8]) -> Result<(), CodecError> {
        let mut used = self.0.len();
        add(&mut used, bytes.len(), MAX_SESSION_V1_BYTES)?;
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn index(&mut self, value: usize) -> Result<(), CodecError> {
        let value = u32::try_from(value).map_err(|_| CodecError::LimitExceeded)?;
        self.write(&value.to_le_bytes())
    }

    fn byte(&mut self, value: u8) -> Result<(), CodecError> {
        self.write(&[value])
    }

    fn optional(&mut self, index: Option<usize>) -> Result<(), CodecError> {
        let wire = match index {
            Some(value) => value.checked_add(1).ok_or(CodecError::LimitExceeded)?,
            None => 0,
        };
        self.index(wire)
    }
}
