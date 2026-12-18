//! Ordered, profile-owned built-in pins. Reading them does not open any tab or view.
//! These entries are runtime metadata: event replay is in-memory and
//! [crate::session::ProfileLayout] does not include them.

use std::{num::NonZeroU64, sync::Arc};

use super::{
    BrowserError, BrowserEvent, BrowserState, Profile, ProfileId, ProfileMode, WorkspaceId,
};

id_type!(EssentialId);

/// A built-in page, not a URL or an instruction to navigate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuiltinPage {
    Start,
    About,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Essential {
    id: EssentialId,
    page: BuiltinPage,
}

impl Essential {
    pub fn id(&self) -> EssentialId {
        self.id
    }

    pub fn page(&self) -> BuiltinPage {
        self.page
    }
}

/// Evidence of the current regular profile opening, not a persistent ID.
/// This is not inherited by an independently created or replayed model.
#[derive(Clone, Debug)]
pub struct EssentialAccess {
    profile_id: ProfileId,
    opening: Arc<()>,
}

impl Profile {
    /// The app obtains this from the regular profile selected for its chrome.
    pub fn essential_access(&self) -> Result<EssentialAccess, BrowserError> {
        check_regular(self)?;
        Ok(EssentialAccess {
            profile_id: self.id(),
            opening: Arc::clone(&self.opening),
        })
    }
}

impl BrowserState {
    /// Return the canonical pin list in append order, even for a workspace
    /// without windows. The workspace is a scope check, not the list's owner.
    pub fn essentials_for_workspace(
        &self,
        access: &EssentialAccess,
        workspace_id: WorkspaceId,
    ) -> Result<&[Essential], BrowserError> {
        Ok(&self.essential_scope(access, workspace_id)?.essentials)
    }

    /// Append the built-in page once per profile, emitting one replay event.
    /// A duplicate does not consume an ID or move the existing entry.
    pub fn add_essential(
        &mut self,
        access: &EssentialAccess,
        workspace_id: WorkspaceId,
        page: BuiltinPage,
    ) -> Result<BrowserEvent, BrowserError> {
        self.essential_scope(access, workspace_id)?;
        let event = BrowserEvent::EssentialAdded {
            profile_id: access.profile_id,
            id: self.next_essential_id()?,
            page,
        };
        self.reduce(event.clone())?;
        Ok(event)
    }

    /// Remove an exact pin without closing a tab. Re-adding the same page
    /// appends a new identity; the old one cannot affect the replacement.
    pub fn remove_essential(
        &mut self,
        access: &EssentialAccess,
        workspace_id: WorkspaceId,
        id: EssentialId,
    ) -> Result<BrowserEvent, BrowserError> {
        self.essential_scope(access, workspace_id)?;
        let event = BrowserEvent::EssentialRemoved {
            profile_id: access.profile_id,
            id,
        };
        self.reduce(event.clone())?;
        Ok(event)
    }

    fn essential_scope(
        &self,
        access: &EssentialAccess,
        workspace_id: WorkspaceId,
    ) -> Result<&Profile, BrowserError> {
        let profile = self
            .profile(access.profile_id)
            .ok_or(BrowserError::StaleEssentialAccess)?;
        if !Arc::ptr_eq(&profile.opening, &access.opening) {
            return Err(BrowserError::StaleEssentialAccess);
        }
        check_regular(profile)?;
        let workspace = self
            .workspace(workspace_id)
            .ok_or(BrowserError::WorkspaceNotFound)?;
        if workspace.profile_id() != profile.id() {
            return Err(BrowserError::WorkspaceProfileMismatch);
        }
        Ok(profile)
    }

    fn next_essential_id(&self) -> Result<EssentialId, BrowserError> {
        self.highest_essential_id
            .map_or(0, EssentialId::get)
            .checked_add(1)
            .and_then(EssentialId::new)
            .ok_or(BrowserError::EssentialIdExhausted)
    }

    pub(super) fn apply_essential_added(
        &mut self,
        profile_id: ProfileId,
        id: EssentialId,
        page: BuiltinPage,
    ) -> Result<(), BrowserError> {
        let expected = self.next_essential_id();
        let profile = self
            .profiles
            .get_mut(&profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        check_regular(profile)?;
        if id != expected? {
            return Err(BrowserError::UnexpectedEssentialId);
        }
        if profile.essentials.iter().any(|pin| pin.page == page) {
            return Err(BrowserError::EssentialAlreadyPresent);
        }
        profile.essentials.push(Essential { id, page });
        self.highest_essential_id = Some(id);
        Ok(())
    }

    pub(super) fn apply_essential_removed(
        &mut self,
        profile_id: ProfileId,
        id: EssentialId,
    ) -> Result<(), BrowserError> {
        let profile = self
            .profiles
            .get_mut(&profile_id)
            .ok_or(BrowserError::ProfileNotFound)?;
        check_regular(profile)?;
        let index = profile
            .essentials
            .iter()
            .position(|pin| pin.id == id)
            .ok_or(BrowserError::EssentialNotFound)?;
        profile.essentials.remove(index);
        Ok(())
    }
}

fn check_regular(profile: &Profile) -> Result<(), BrowserError> {
    if profile.mode() == ProfileMode::Regular {
        Ok(())
    } else {
        Err(BrowserError::PrivateProfile)
    }
}
