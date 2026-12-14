//! One registry per engine session. Keep it alive across view replacements.
use super::{BrowserState, TabId, WindowId};
use std::{collections::HashMap, num::NonZeroU64};

id_type!(ViewId);
id_type!(NavigationId);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    tab: TabId,
    view: ViewId,
    generation: u64,
}
impl Binding {
    pub fn tab(self) -> TabId {
        self.tab
    }
    pub fn view(self) -> ViewId {
        self.view
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Navigation {
    binding: Binding,
    id: NavigationId,
}
impl Navigation {
    pub fn id(self) -> NavigationId {
        self.id
    }
    pub fn binding(self) -> Binding {
        self.binding
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistryError {
    UnknownTab,
    WrongOwner,
    Occupied,
    Stale,
    Exhausted,
}

#[derive(Default)]
pub struct Registry {
    by_tab: HashMap<TabId, Binding>,
    by_view: HashMap<ViewId, Binding>,
    pending: HashMap<TabId, Navigation>,
    sequence: u64,
}

impl Registry {
    fn next(&mut self) -> Result<u64, RegistryError> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(RegistryError::Exhausted)?;
        Ok(self.sequence)
    }
    pub fn bind(
        &mut self,
        state: &BrowserState,
        owner: WindowId,
        tab: TabId,
        view: ViewId,
    ) -> Result<Binding, RegistryError> {
        let model = state.tab(tab).ok_or(RegistryError::UnknownTab)?;
        if model.window_id() != owner {
            return Err(RegistryError::WrongOwner);
        }
        if self.by_tab.contains_key(&tab) || self.by_view.contains_key(&view) {
            return Err(RegistryError::Occupied);
        }
        let binding = Binding {
            tab,
            view,
            generation: self.next()?,
        };
        self.by_tab.insert(tab, binding);
        self.by_view.insert(view, binding);
        Ok(binding)
    }
    pub fn lookup(&self, view: ViewId) -> Option<Binding> {
        self.by_view.get(&view).copied()
    }
    pub fn for_tab(&self, tab: TabId) -> Option<Binding> {
        self.by_tab.get(&tab).copied()
    }
    /// A newer navigation supersedes the pending one for this tab only.
    pub fn navigate(&mut self, binding: Binding) -> Result<Navigation, RegistryError> {
        if self.lookup(binding.view) != Some(binding) {
            return Err(RegistryError::Stale);
        }
        let id = NavigationId::new(self.next()?).ok_or(RegistryError::Exhausted)?;
        let request = Navigation { binding, id };
        self.pending.insert(binding.tab, request);
        Ok(request)
    }
    pub fn complete(&mut self, request: Navigation) -> bool {
        let tab = request.binding.tab;
        if self.pending.get(&tab) != Some(&request) {
            return false;
        }
        self.pending.remove(&tab);
        true
    }
    pub fn detach(&mut self, binding: Binding) -> bool {
        if self.lookup(binding.view) != Some(binding) {
            return false;
        }
        self.by_view.remove(&binding.view);
        self.by_tab.remove(&binding.tab);
        self.pending.remove(&binding.tab);
        true
    }
}
