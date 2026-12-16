use super::{
    BrowserState, ProfileId, ProfileMode, normalized_name, profile_storage_id::ProfileStorageId,
};
use std::{
    collections::{BTreeMap, HashMap, btree_map::Entry},
    sync::Arc,
};

/// Profile metadata keyed by durable storage ID, not display name.
///
/// This is a validated in-memory catalog of supplied records. It does not
/// load files, open profiles, or assign live browser IDs.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProfileCatalog {
    by_id: BTreeMap<ProfileStorageId, String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileCatalogError {
    DuplicateId(ProfileStorageId),
    EmptyName(ProfileStorageId),
}

impl ProfileCatalog {
    /// Build a catalog only when the entire batch has distinct IDs and names
    /// that are nonempty after trimming. Different IDs may share a name.
    pub fn from_entries(
        entries: impl IntoIterator<Item = (ProfileStorageId, String)>,
    ) -> Result<Self, ProfileCatalogError> {
        let mut by_id = BTreeMap::new();
        for (id, name) in entries {
            let name = normalized_name(name).map_err(|_| ProfileCatalogError::EmptyName(id))?;
            match by_id.entry(id) {
                Entry::Vacant(slot) => {
                    slot.insert(name);
                }
                Entry::Occupied(_) => return Err(ProfileCatalogError::DuplicateId(id)),
            }
        }
        Ok(Self { by_id })
    }

    /// Find a display name by exact ID. Unknown IDs never select a default.
    pub fn display_name(&self, id: ProfileStorageId) -> Option<&str> {
        self.by_id.get(&id).map(String::as_str)
    }

    /// List metadata in stable storage ID order.
    pub fn entries(&self) -> impl ExactSizeIterator<Item = (ProfileStorageId, &str)> + '_ {
        self.by_id.iter().map(|(&id, name)| (id, name.as_str()))
    }
}

/// Immutable one-to-one associations for specific live profile openings.
/// The numeric accessors report the stored mapping only. Use
/// [`Self::storage_id_in`] when referring to a profile in a live model.
/// Neither accessor grants access to profile storage.
#[derive(Debug)]
pub struct ProfileBindings {
    by_storage: HashMap<ProfileStorageId, ProfileId>,
    by_live: HashMap<ProfileId, LiveProfileBinding>,
}

#[derive(Debug)]
struct LiveProfileBinding {
    storage: ProfileStorageId,
    opening: Arc<()>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileBindingError {
    UnknownStorage(ProfileStorageId),
    UnknownLive(ProfileId),
    PrivateProfile(ProfileId),
    DuplicateStorage(ProfileStorageId),
    DuplicateLive(ProfileId),
}

impl ProfileCatalog {
    /// Validate explicit pairs supplied by the owner of the model. Never
    /// infer an association from display names, numeric values or iteration
    /// order. Unselected catalog entries and live profiles remain unbound.
    /// A private profile in any pair rejects the entire batch.
    pub fn bind_profiles(
        &self,
        state: &BrowserState,
        pairs: impl IntoIterator<Item = (ProfileStorageId, ProfileId)>,
    ) -> Result<ProfileBindings, ProfileBindingError> {
        let mut by_storage = HashMap::new();
        let mut by_live = HashMap::new();
        for (storage, live) in pairs {
            if !self.by_id.contains_key(&storage) {
                return Err(ProfileBindingError::UnknownStorage(storage));
            }
            let profile = state
                .profile(live)
                .ok_or(ProfileBindingError::UnknownLive(live))?;
            if profile.mode() != ProfileMode::Regular {
                return Err(ProfileBindingError::PrivateProfile(live));
            }
            if by_storage.insert(storage, live).is_some() {
                return Err(ProfileBindingError::DuplicateStorage(storage));
            }
            let binding = LiveProfileBinding {
                storage,
                opening: Arc::clone(&profile.opening),
            };
            if by_live.insert(live, binding).is_some() {
                return Err(ProfileBindingError::DuplicateLive(live));
            }
        }
        Ok(ProfileBindings {
            by_storage,
            by_live,
        })
    }
}

impl ProfileBindings {
    /// Inspect the stored mapping; this cannot verify any current model.
    pub fn live_id(&self, storage: ProfileStorageId) -> Option<ProfileId> {
        self.by_storage.get(&storage).copied()
    }

    /// Inspect the stored mapping; this cannot verify any current model.
    pub fn storage_id(&self, live: ProfileId) -> Option<ProfileStorageId> {
        self.by_live.get(&live).map(|binding| binding.storage)
    }

    /// Return the storage ID only when this state has the same live regular
    /// profile opening used to create the binding. Independently created or
    /// replayed profiles do not match, even with identical IDs and names.
    /// Cloning the state preserves existing openings. This is a lookup only,
    /// not a permission to open or write any files.
    pub fn storage_id_in(&self, state: &BrowserState, live: ProfileId) -> Option<ProfileStorageId> {
        let binding = self.by_live.get(&live)?;
        let profile = state.profile(live)?;
        (profile.mode() == ProfileMode::Regular && Arc::ptr_eq(&binding.opening, &profile.opening))
            .then_some(binding.storage)
    }
}
