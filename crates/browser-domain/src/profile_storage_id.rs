use std::{error::Error, fmt, num::NonZeroU128, str::FromStr};

/// Persistent profile identity, distinct from the live model's [`super::ProfileId`].
///
/// The registry supplies non-nil UUID bits or their canonical lowercase
/// 8-4-4-4-12 display form. Only that single profile directory component
/// parses, not a path or a display name. No UUID generation or version check.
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

/// Invalid canonical spelling or a nil identity. Never retains the input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseProfileStorageIdError;

impl fmt::Display for ParseProfileStorageIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid canonical profile ID")
    }
}

impl Error for ParseProfileStorageIdError {}

impl FromStr for ProfileStorageId {
    type Err = ParseProfileStorageIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 36 {
            return Err(ParseProfileStorageIdError);
        }

        // Four fixed separators leave exactly 32 hexadecimal digits. Check
        // bytes directly: only the ASCII form emitted by Display is accepted.
        let mut bits = 0_u128;
        for (index, byte) in text.bytes().enumerate() {
            if matches!(index, 8 | 13 | 18 | 23) {
                if byte != b'-' {
                    return Err(ParseProfileStorageIdError);
                }
                continue;
            }
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                _ => return Err(ParseProfileStorageIdError),
            };
            bits = (bits << 4) | u128::from(digit);
        }
        Self::from_uuid_bits(bits).ok_or(ParseProfileStorageIdError)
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
