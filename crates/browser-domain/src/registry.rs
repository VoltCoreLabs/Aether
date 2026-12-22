//! One registry per supervised engine. Keep it alive across process and view replacements.
use super::{BrowserState, TabId, WindowId};
use std::{
    collections::HashMap,
    num::NonZeroU64,
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

pub mod controlled_get;
mod https_origin;
pub use https_origin::{HttpsNavigationScope, HttpsScopeError};

id_type!(ViewId);
id_type!(NavigationId);

// Process-local identity, not a wire ID. Local counters can coincide across
// registries, including one created after its predecessor was dropped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RegistryId(u64);

impl Default for RegistryId {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .expect("registry identity exhausted");
        Self(id)
    }
}

/// Token for routing a supervised child process's lifecycle notification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EngineEpoch(RegistryId, u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    owner: RegistryId,
    window: WindowId,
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

struct BoundOpening {
    binding: Binding,
    // Preserve identity without retaining the live opening or its resources.
    // The weak reference also keeps its allocation address from being reused.
    opening: Weak<()>,
}

#[derive(Default)]
pub struct Registry {
    owner: RegistryId,
    by_tab: HashMap<TabId, BoundOpening>,
    by_view: HashMap<ViewId, Binding>,
    // One current preparation per window. Dropping its token abandons the
    // work without retaining a window, tab or host resource in the registry.
    lazy: HashMap<WindowId, (TabId, Weak<()>)>,
    pending: HashMap<TabId, Navigation>,
    sequence: u64,
    epoch: u64,
}

impl Registry {
    fn next(&mut self) -> Result<u64, RegistryError> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(RegistryError::Exhausted)?;
        Ok(self.sequence)
    }
    pub fn engine_epoch(&self) -> EngineEpoch {
        EngineEpoch(self.owner, self.epoch)
    }

    /// Retire the mappings and unfinished requests for a stopped child.
    /// The caller captures its epoch when launching, so a late exit notification
    /// cannot remove bindings created for the replacement process.
    pub fn invalidate_engine(&mut self, exited: EngineEpoch) -> Result<bool, RegistryError> {
        if exited != self.engine_epoch() {
            return Ok(false);
        }
        self.epoch = self.next()?;
        self.by_tab.clear();
        self.by_view.clear();
        self.pending.clear();
        self.lazy.clear();
        Ok(true)
    }

    pub(super) fn begin_lazy(
        &mut self,
        window: WindowId,
        tab: TabId,
    ) -> Result<Arc<()>, RegistryError> {
        if self.for_tab(tab).is_some() {
            return Err(RegistryError::Occupied);
        }
        self.lazy.retain(|_, (_, key)| key.strong_count() > 0);
        let key = Arc::new(());
        self.lazy.insert(window, (tab, Arc::downgrade(&key)));
        Ok(key)
    }

    pub(super) fn is_current_lazy(&self, window: WindowId, key: &Arc<()>) -> bool {
        self.lazy
            .get(&window)
            .is_some_and(|(_, current)| current.ptr_eq(&Arc::downgrade(key)))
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
            owner: self.owner,
            window: owner,
            tab,
            view,
            generation: self.next()?,
        };
        self.by_tab.insert(
            tab,
            BoundOpening {
                binding,
                opening: Arc::downgrade(&model.opening),
            },
        );
        self.by_view.insert(view, binding);
        // Consume only on success, including an ordinary bind of this tab.
        if self
            .lazy
            .get(&owner)
            .is_some_and(|(requested, _)| *requested == tab)
        {
            self.lazy.remove(&owner);
        }
        Ok(binding)
    }
    pub fn lookup(&self, view: ViewId) -> Option<Binding> {
        self.by_view.get(&view).copied()
    }
    /// Look up the retained binding by numeric tab ID for ownership/cleanup.
    /// The binding may still be retained after that tab opening closed.
    pub fn for_tab(&self, tab: TabId) -> Option<Binding> {
        self.by_tab.get(&tab).map(|bound| bound.binding)
    }
    /// Resolve a binding for the pane's exact live tab opening in current
    /// display order. A retained view for a closed opening is not live
    /// again when a new tab opening reuses the same tab ID. An empty or
    /// unbound pane has no target; another pane never fills it.
    /// This does not activate a view or prove it is ready to paint.
    pub fn visible_binding(
        &self,
        state: &BrowserState,
        window: WindowId,
        pane: usize,
    ) -> Option<Binding> {
        let tab = *state.window(window)?.visible_layout()?.tabs().get(pane)?;
        let model = state.tab(tab)?;
        let bound = self.by_tab.get(&tab)?;
        (model.window_id() == window
            && bound.binding.window == window
            && std::ptr::eq(bound.opening.as_ptr(), Arc::as_ptr(&model.opening)))
        .then_some(bound.binding)
    }

    /// Check the model's target immediately before dispatching input. `pane`
    /// is the zero-based layout position, not a transport slot. `state` must
    /// be the same model passed to [`Self::bind`].
    ///
    /// This does not confirm native web-content focus, transport focus
    /// generation, or surface coordinates; the input adapter still must.
    pub fn matches_focused_pane(
        &self,
        state: &BrowserState,
        window: WindowId,
        pane: usize,
        expected: Binding,
    ) -> bool {
        state.focused_window() == Some(window)
            && state
                .window(window)
                .is_some_and(|model| model.active_tab() == Some(expected.tab()))
            && self.visible_binding(state, window, pane) == Some(expected)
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

    /// Capture the current request when a stop action is issued. A tab ID
    /// alone is not enough: a detached view may have been replaced.
    pub fn pending_for(&self, binding: Binding) -> Option<Navigation> {
        self.pending
            .get(&binding.tab)
            .copied()
            .filter(|request| request.binding == binding)
    }

    /// Check a navigation issued by this registry without consuming it.
    /// Only the current request for the live binding can still be pending.
    /// This checks an in-process token, not data received from the engine.
    pub fn is_pending(&self, request: Navigation) -> bool {
        self.pending.get(&request.binding.tab) == Some(&request)
    }

    /// Retire a load only if the action still targets its original view and
    /// request. This rejects late completions locally; it does not stop Servo.
    pub fn cancel(&mut self, target: Binding, request: Navigation) -> bool {
        target == request.binding && self.retire(request)
    }

    pub fn complete(&mut self, request: Navigation) -> bool {
        self.retire(request)
    }

    fn retire(&mut self, request: Navigation) -> bool {
        if !self.is_pending(request) {
            return false;
        }
        self.pending.remove(&request.binding.tab);
        true
    }

    /// After closing a window in the same model passed to [`Self::bind`],
    /// retire its bindings, pending navigations and pending lazy opening in
    /// this registry only, even when no view has been attached yet.
    /// The host must call this for each affected registry and dispose of the
    /// returned views itself. Results are ordered by tab ID.
    ///
    /// An open or unknown window returns [`RegistryError::Stale`] without
    /// changes. A repeated close notification returns an empty list.
    pub fn detach_closed_window(
        &mut self,
        state: &BrowserState,
        window: WindowId,
    ) -> Result<Vec<Binding>, RegistryError> {
        if !state.retired_windows.contains(&window) {
            return Err(RegistryError::Stale);
        }

        self.lazy.remove(&window);

        // Retained views may outlive the window's bounded closed-tab history.
        // Use the owner captured at bind time, never a later tab-ID lookup.
        let mut retired: Vec<_> = self
            .by_tab
            .values()
            .map(|bound| bound.binding)
            .filter(|binding| binding.window == window)
            .collect();
        retired.sort_unstable_by_key(|binding| binding.tab);
        for &binding in &retired {
            self.detach(binding);
        }
        Ok(retired)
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
