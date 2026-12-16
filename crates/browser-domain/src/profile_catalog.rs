use super::{normalized_name, profile_storage_id::ProfileStorageId};
use std::collections::{BTreeMap, btree_map::Entry};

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
