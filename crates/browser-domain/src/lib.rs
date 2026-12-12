use std::num::NonZeroU64;

/// Идентификатор вкладки, независимый от её позиции. Ноль зарезервирован.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabId(NonZeroU64);

impl TabId {
    pub fn new(value: u64) -> Option<Self> {
        NonZeroU64::new(value).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }
}
