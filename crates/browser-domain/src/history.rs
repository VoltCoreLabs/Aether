//! Bounded in-memory projection of confirmations from a trusted caller.
//!
//! This accepts neither raw engine messages nor registry completions. A caller
//! must already know that a navigation committed and who owns it. This module
//! uses opaque page labels, not URLs or input captured from the browser.

use std::{
    collections::HashSet,
    num::{NonZeroU64, NonZeroUsize},
    sync::Arc,
};

use super::{BrowserState, Profile, ProfileId, ProfileMode, WindowId};

id_type!(CommitId);
id_type!(HistoryPageId);

/// Caller-confirmed visit to a synthetic local page. A producer must supply a
/// distinct ID for each commit within this projection and reuse it on retry.
/// The projection does not authenticate or establish the navigation commit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfirmedVisit {
    pub id: CommitId,
    pub window_id: WindowId,
    pub page: HistoryPageId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordVisit {
    Recorded,
    AlreadyRecorded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryError {
    ProfileNotFound,
    PrivateProfile,
    DifferentOpening,
    WindowNotFound,
    WindowOutsideProfile,
    ConflictingCommit,
    /// The ID belongs to a visit deliberately deleted in this projection.
    DeletedCommit,
    Full,
}

/// One regular profile's live projection, not a persistent history store.
/// The caller sets the positive capacity shared by retained visits and IDs of
/// deleted visits. There is no eviction: new records fail at capacity, and
/// exact retries of retained commits remain idempotent.
pub struct HistoryProjection {
    profile_id: ProfileId,
    opening: Arc<()>,
    capacity: NonZeroUsize,
    entries: Vec<ConfirmedVisit>,
    deleted: HashSet<CommitId>,
}

impl HistoryProjection {
    pub fn new(
        state: &BrowserState,
        profile_id: ProfileId,
        capacity: NonZeroUsize,
    ) -> Result<Self, HistoryError> {
        let profile = regular_profile(state, profile_id)?;
        Ok(Self {
            profile_id,
            opening: Arc::clone(&profile.opening),
            capacity,
            entries: Vec::new(),
            deleted: HashSet::new(),
        })
    }

    /// Retained commits in first-confirmed order for the same live profile.
    pub fn entries(&self, state: &BrowserState) -> Result<&[ConfirmedVisit], HistoryError> {
        self.check_opening(state)?;
        Ok(&self.entries)
    }

    /// Remove a retained visit by exact commit ID for the same live profile.
    /// An absent or already deleted ID returns false without changing history.
    /// Only the removed ID stays in the capacity budget, so later confirmations
    /// cannot restore that visit within this projection's lifetime.
    pub fn delete_visit(
        &mut self,
        state: &BrowserState,
        id: CommitId,
    ) -> Result<bool, HistoryError> {
        self.check_opening(state)?;
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return Ok(false);
        };
        self.entries.remove(index);
        self.deleted.insert(id);
        Ok(true)
    }

    /// Clear all retained visits for this same live regular profile opening.
    ///
    /// The count does not include already deleted visits. Their IDs and IDs
    /// cleared here remain in the original budget for this projection's
    /// lifetime, so later confirmations cannot bring the visits back.
    pub fn clear_visits(&mut self, state: &BrowserState) -> Result<usize, HistoryError> {
        self.check_opening(state)?;
        let cleared = self.entries.len();
        self.deleted
            .extend(self.entries.drain(..).map(|visit| visit.id));
        Ok(cleared)
    }

    /// Project a trusted confirmation from a currently owned window. No
    /// model or registry changes occur. A rejected visit leaves the history
    /// unchanged, including when a producer reuses an ID for a different visit.
    pub fn record_confirmed(
        &mut self,
        state: &BrowserState,
        visit: ConfirmedVisit,
    ) -> Result<RecordVisit, HistoryError> {
        self.check_opening(state)?;
        let window = state
            .window(visit.window_id)
            .ok_or(HistoryError::WindowNotFound)?;
        if window.profile_id() != self.profile_id {
            return Err(HistoryError::WindowOutsideProfile);
        }
        if self.deleted.contains(&visit.id) {
            return Err(HistoryError::DeletedCommit);
        }
        if let Some(recorded) = self.entries.iter().find(|entry| entry.id == visit.id) {
            return if *recorded == visit {
                Ok(RecordVisit::AlreadyRecorded)
            } else {
                Err(HistoryError::ConflictingCommit)
            };
        }
        if self.entries.len() + self.deleted.len() >= self.capacity.get() {
            return Err(HistoryError::Full);
        }
        self.entries.push(visit);
        Ok(RecordVisit::Recorded)
    }

    fn check_opening(&self, state: &BrowserState) -> Result<(), HistoryError> {
        let profile = regular_profile(state, self.profile_id)?;
        if !Arc::ptr_eq(&self.opening, &profile.opening) {
            return Err(HistoryError::DifferentOpening);
        }
        Ok(())
    }
}

fn regular_profile(state: &BrowserState, id: ProfileId) -> Result<&Profile, HistoryError> {
    let profile = state.profile(id).ok_or(HistoryError::ProfileNotFound)?;
    if profile.mode() != ProfileMode::Regular {
        return Err(HistoryError::PrivateProfile);
    }
    Ok(profile)
}
