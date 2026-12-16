use std::{fmt, num::NonZeroU128};

/// Persistent profile identity, distinct from the live model's [`super::ProfileId`].
///
/// The profile registry supplies the non-nil UUID bits. This type does not
/// generate, parse, or check UUID version fields. Its canonical display form is
/// a single relative path component for the profile's directory.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ProfileStorageId(NonZeroU128);

impl ProfileStorageId {
    /// Wrap UUID bits in conventional big-endian group order; reject nil.
    pub fn from_uuid_bits(bits: u128) -> Option<Self> {
        NonZeroU128::new(bits).map(Self)
    }

    pub const fn uuid_bits(self) -> u128 {
        self.0.get()
    }
}

impl fmt::Display for ProfileStorageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bits = self.uuid_bits();
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            bits >> 96,
            (bits >> 80) & 0xffff,
            (bits >> 64) & 0xffff,
            (bits >> 48) & 0xffff,
            bits & 0xffff_ffff_ffff,
        )
    }
}
