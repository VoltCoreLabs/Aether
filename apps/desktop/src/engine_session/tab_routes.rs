//! The default window's future single-selection AE02 adapter. No launch or
//! backend selection here. A returning opening requires a solicited activation lease.
use browser_domain::{
    BrowserCommand, BrowserState, TabId, WindowId,
    registry::{Binding, Registry, ViewId},
};
use render_bridge::{
    control::Control,
    split::{
        ActivationFrame, BindingGeneration, BuiltinPage, Change, Command, Event, Focus, FocusGate,
        FocusGeneration, Frame, FrameKey, HistoryAvailability, Message, PageField, RequestId,
        RoutedInput, SessionId, SizeGeneration, Slot, Surface, View, WebInput,
    },
};
use std::io;

const SLOTS: [Slot; 2] = [Slot::A, Slot::B];

fn index(slot: Slot) -> usize {
    usize::from(slot == Slot::B)
}

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "local tab route is not ready")
}

/// A render-time action belongs to an exact tab opening, not merely a TabId.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TabRoute {
    binding: Binding,
    surface: Surface,
}

impl TabRoute {
    pub fn tab(self) -> TabId {
        self.binding.tab()
    }

    pub fn surface(self) -> Surface {
        self.surface
    }
}

/// Toolbar and sidebar intents for one AE02 window. All existing-tab actions
/// carry the opening captured by the render that offered the action.
#[derive(Clone, Copy)]
pub enum TabAction {
    Open(TabId),
    Select(TabRoute),
    Close(TabRoute),
    Navigate(TabRoute, BuiltinPage),
    QueryHistory(TabRoute),
    RequestActivationFrame(TabRoute),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Hello,
    Connected,
    Retired,
}

struct Tab {
    route: TabRoute,
    selected_before: bool,
    history: HistoryAvailability,
}

#[derive(Clone, Copy)]
enum Effect {
    Open(TabRoute),
    Select,
    Close(TabRoute),
    Navigate,
    History(TabRoute),
}

impl Effect {
    fn topology(self) -> bool {
        matches!(self, Self::Open(_) | Self::Select | Self::Close(_))
    }
}

#[derive(Clone, Copy)]
struct Returning {
    route: TabRoute,
    applied: RequestId,
    requested: Option<RequestId>,
}

struct Pending {
    id: RequestId,
    effect: Effect,
    model: Option<BrowserState>,
}

/// One BrowserState window backed by one owned, single-selection AE02 stream.
/// Only matching replies commit topology. The caller must retire this adapter
/// on stream loss; it must not reuse it for another child process.
pub struct TabRoutes {
    session: SessionId,
    window: WindowId,
    browser: BrowserState,
    registry: Registry,
    tabs: [Option<Tab>; 2],
    phase: Phase,
    waiting: Option<Pending>,
    request: u64,
    can_install: bool,
    returning: Option<Returning>,
    newest_frame: Option<FrameKey>,
    focus_version: u64,
    focus: Option<Focus>,
    focus_gate: FocusGate,
    waiting_focus: bool,
}

impl TabRoutes {
    pub fn new(session: SessionId, browser: BrowserState, window: WindowId) -> io::Result<Self> {
        if browser
            .window(window)
            .is_none_or(|model| model.tabs().len() != 1)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected one initial local tab",
            ));
        }
        Ok(Self {
            session,
            window,
            browser,
            registry: Registry::default(),
            tabs: [None, None],
            phase: Phase::Hello,
            waiting: None,
            request: 0,
            can_install: false,
            returning: None,
            newest_frame: None,
            focus_version: 0,
            focus: None,
            focus_gate: FocusGate::new(session),
            waiting_focus: false,
        })
    }

    pub fn browser(&self) -> &BrowserState {
        &self.browser
    }

    pub fn route(&self, tab: TabId) -> Option<TabRoute> {
        let binding = self.registry.for_tab(tab)?;
        self.tabs
            .iter()
            .flatten()
            .find(|view| view.route.binding == binding)
            .map(|view| view.route)
    }

    /// Identity for tab chrome only; it is not permission to show pixels.
    pub fn selected_tab(&self) -> Option<TabId> {
        self.selected_route().map(TabRoute::tab)
    }

    fn selected_route(&self) -> Option<TabRoute> {
        self.route(self.browser.window(self.window)?.active_tab()?)
    }

    /// Call once after the transport has checked the exact AE02 hello.
    pub fn hello(&mut self, send: impl FnOnce(Command) -> io::Result<()>) -> io::Result<()> {
        if self.phase != Phase::Hello {
            return Err(unavailable());
        }
        let tab = self
            .browser
            .window(self.window)
            .and_then(|window| window.active_tab())
            .ok_or_else(unavailable)?;
        self.phase = Phase::Connected;
        self.open_in(tab, self.browser.clone(), send)
            .inspect_err(|_| self.disconnect())
    }

    pub fn dispatch(
        &mut self,
        action: TabAction,
        send: impl FnOnce(Command) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.phase != Phase::Connected || self.waiting.is_some() {
            return Err(unavailable());
        }
        let window_id = self.window;
        match action {
            TabAction::Open(tab) => {
                let mut next = self.browser.clone();
                let previous = next
                    .window(window_id)
                    .and_then(|window| window.active_tab());
                Self::apply(&mut next, BrowserCommand::OpenTab { id: tab, window_id })?;
                // AE02 Open stages the peer, without selecting it.
                if let Some(tab_id) = previous {
                    Self::apply(&mut next, BrowserCommand::ActivateTab { window_id, tab_id })?;
                }
                self.open_in(tab, next, send)
            }
            TabAction::Select(route) | TabAction::Close(route) => {
                let tab_id = route.tab();
                if self.route(tab_id) != Some(route) {
                    return Err(unavailable());
                }
                let view = route.surface.view;
                let (model, wire, effect) = if matches!(action, TabAction::Select(_)) {
                    if self.selected_route() == Some(route) {
                        return Ok(());
                    }
                    (
                        BrowserCommand::ActivateTab { window_id, tab_id },
                        Change::Select(view),
                        Effect::Select,
                    )
                } else {
                    (
                        BrowserCommand::CloseTab { window_id, tab_id },
                        Change::Close(view),
                        Effect::Close(route),
                    )
                };
                let id = self.next_request()?;
                let mut next = self.browser.clone();
                Self::apply(&mut next, model)?;
                send(Command::Change(id, wire))?;
                self.focus = None; // The host clears focus for Select and Close.
                self.waiting_focus = false;
                self.waiting = Some(Pending {
                    id,
                    effect,
                    model: Some(next),
                });
                Ok(())
            }
            TabAction::RequestActivationFrame(route) => {
                let ticket = self
                    .returning
                    .filter(|ticket| {
                        ticket.route == route
                            && ticket.requested.is_none()
                            && self.selected_route() == Some(route)
                    })
                    .ok_or_else(unavailable)?;
                let request = self.next_request()?;
                send(Command::RequestActivationFrame {
                    request,
                    activation: ticket.applied,
                    target: route.surface,
                })?;
                self.returning = Some(Returning {
                    requested: Some(request),
                    ..ticket
                });
                Ok(())
            }
            TabAction::Navigate(route, _) | TabAction::QueryHistory(route) => {
                if !self.ready(route) {
                    return Err(unavailable());
                }
                let id = self.next_request()?;
                let (command, effect) = if let TabAction::Navigate(_, page) = action {
                    (
                        Command::Navigate(id, route.surface.view, page),
                        Effect::Navigate,
                    )
                } else {
                    (
                        Command::QueryHistory(id, route.surface),
                        Effect::History(route),
                    )
                };
                send(command)?;
                self.set_history(route, HistoryAvailability::Unknown);
                self.waiting = Some(Pending {
                    id,
                    effect,
                    model: None,
                });
                Ok(())
            }
        }
    }

    fn open_in(
        &mut self,
        tab: TabId,
        next: BrowserState,
        send: impl FnOnce(Command) -> io::Result<()>,
    ) -> io::Result<()> {
        let slot = SLOTS
            .into_iter()
            .find(|&slot| self.tabs[index(slot)].is_none())
            .ok_or_else(unavailable)?;
        let id = self.next_request()?;
        let binding = self
            .registry
            .bind(
                &next,
                self.window,
                tab,
                ViewId::new(index(slot) as u64 + 1).unwrap(),
            )
            .map_err(|error| io::Error::other(format!("local tab binding failed: {error:?}")))?;
        let view = View {
            slot,
            generation: BindingGeneration::new(id.get()).unwrap(),
        };
        let route = TabRoute {
            binding,
            surface: Surface {
                view,
                size: SizeGeneration::new(1).unwrap(),
            },
        };
        if let Err(error) = send(Command::Change(id, Change::Open(view))) {
            self.registry.detach(binding);
            return Err(error);
        }
        self.waiting = Some(Pending {
            id,
            effect: Effect::Open(route),
            model: Some(next),
        });
        Ok(())
    }

    fn apply(state: &mut BrowserState, command: BrowserCommand) -> io::Result<()> {
        state.dispatch(command).map(|_| ()).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid local tab action: {error:?}"),
            )
        })
    }

    fn next_request(&mut self) -> io::Result<RequestId> {
        if self.phase != Phase::Connected || self.waiting.is_some() {
            return Err(unavailable());
        }
        let id = self
            .request
            .checked_add(1)
            .and_then(RequestId::new)
            .ok_or_else(|| io::Error::other("AE02 tab request identity exhausted"))?;
        self.request = id.get();
        Ok(id)
    }

    pub fn event(&mut self, message: Message<Event>) -> io::Result<()> {
        if self.phase != Phase::Connected || message.session != self.session {
            return Ok(());
        }
        match message.body {
            Event::Applied(id) => {
                if self
                    .returning
                    .is_some_and(|ticket| ticket.requested == Some(id))
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "expected an activation prefix and frame",
                    ));
                }
                if let Some(pending) = self.waiting.take_if(|pending| pending.id == id) {
                    if matches!(pending.effect, Effect::History(_)) {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "expected typed local history",
                        ));
                    }
                    self.commit(pending);
                }
            }
            Event::Rejected(id) => {
                if let Some(ticket) = self.returning.as_mut()
                    && ticket.requested == Some(id)
                {
                    // Keep the placeholder. A later explicit pull may retry.
                    ticket.requested = None;
                    return Ok(());
                }
                if let Some(pending) = self.waiting.take_if(|pending| pending.id == id) {
                    if let Effect::Open(route) = pending.effect {
                        self.registry.detach(route.binding);
                    }
                    return Err(io::Error::other("Servo refused the local tab request"));
                }
            }
            Event::FocusConfirmed(_) | Event::FocusRejected(_) => {
                if self.focus_gate.reply(&message) {
                    self.waiting_focus = false;
                }
            }
            Event::Page(page) => match page.field {
                PageField::History(report) => {
                    let Some(route) = self.selected_route() else {
                        return Ok(());
                    };
                    if route.surface.view == page.view && route.surface.size == report.size
                        && self.waiting.take_if(|pending| {
                            pending.id == report.request
                                && matches!(pending.effect, Effect::History(target) if target == route)
                        }).is_some()
                    {
                        self.set_history(route, report.availability);
                    }
                }
                PageField::Url | PageField::Load => {
                    if let Some(tab) = self.tabs[index(page.view.slot)].as_mut()
                        && tab.route.surface.view == page.view
                    {
                        tab.history = HistoryAvailability::Unknown;
                    }
                }
                _ => {}
            },
        }
        Ok(())
    }

    fn commit(&mut self, pending: Pending) {
        let before = self.selected_route();
        match pending.effect {
            Effect::Open(route) => {
                self.tabs[index(route.surface.view.slot)] = Some(Tab {
                    route,
                    selected_before: false,
                    history: HistoryAvailability::Unknown,
                })
            }
            Effect::Close(route) => {
                self.registry.detach(route.binding);
                self.tabs[index(route.surface.view.slot)] = None;
            }
            _ => {}
        }
        if let Some(model) = pending.model {
            self.browser = model;
        }
        let selected = self.selected_route();
        if selected != before {
            self.newest_frame = None;
            self.focus = None;
            self.waiting_focus = false;
            self.can_install = selected.is_some_and(|route| {
                let tab = self.tabs[index(route.surface.view.slot)].as_mut().unwrap();
                tab.history = HistoryAvailability::Unknown;
                !std::mem::replace(&mut tab.selected_before, true)
            });
            self.returning = selected
                .filter(|_| !self.can_install)
                .map(|route| Returning {
                    route,
                    applied: pending.id,
                    requested: None,
                });
        }
    }

    /// Hand off a complete selected-tab transport lease. A well-formed but
    /// superseded observation releases its credit without painting anything.
    pub fn leased_frame(
        &mut self,
        activation: Option<ActivationFrame>,
        frame: Frame,
        install: impl FnOnce(TabRoute, Frame) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(report) = activation else {
            return self.frame(frame, install);
        };
        let Some(ticket) = self.returning else {
            return Ok(());
        };
        let key = frame.key();
        if self.phase != Phase::Connected
            || self.selected_route() != Some(ticket.route)
            || ticket.requested != Some(report.request)
            || ticket.applied != report.activation
            || key.session != self.session
            || key.tag.surface != ticket.route.surface
            || key.tag != report.frame_tag(ticket.route.surface.view)
        {
            return Ok(());
        }
        if self
            .waiting
            .as_ref()
            .is_some_and(|pending| pending.effect.topology())
        {
            // A topology reply may leave the selection unchanged (e.g. open
            // an inactive peer). Then a new pull is eligible, never this one.
            self.returning = Some(Returning {
                requested: None,
                ..ticket
            });
            return Ok(());
        }
        install(ticket.route, frame)?;
        self.newest_frame = Some(key);
        self.can_install = true;
        self.returning = None;
        Ok(())
    }

    /// Takes an already verified ordinary transport lease's frame; if not eligible,
    /// drops its pixels without installing them. Caller can then ACK release.
    pub fn frame(
        &mut self,
        frame: Frame,
        install: impl FnOnce(TabRoute, Frame) -> io::Result<()>,
    ) -> io::Result<()> {
        let key = frame.key();
        let Some(route) = self.selected_route().filter(|route| {
            self.presentable(*route)
                && key.session == self.session
                && key.tag.surface == route.surface
        }) else {
            return Ok(());
        };
        if self
            .newest_frame
            .is_none_or(|last| key.tag.sequence > last.tag.sequence)
        {
            install(route, frame)?;
            self.newest_frame = Some(key);
        }
        Ok(())
    }

    fn presentable(&self, route: TabRoute) -> bool {
        // After reselect, even a higher sequence may already have been in the
        // old host frame lane. Only the exact solicited receipt can reopen it.
        self.phase == Phase::Connected
            && self.can_install
            && self.selected_route() == Some(route)
            && !self
                .waiting
                .as_ref()
                .is_some_and(|pending| pending.effect.topology())
    }

    /// Check the exact key stored with the cached image before painting it.
    /// Draw the placeholder if the route or frame is not current.
    pub fn can_paint(&self, cached: FrameKey) -> bool {
        !self.waiting_focus
            && self.newest_frame == Some(cached)
            && self.selected_route().is_some_and(|route| {
                self.presentable(route)
                    && cached.session == self.session
                    && cached.tag.surface == route.surface
            })
    }

    fn ready(&self, route: TabRoute) -> bool {
        self.presentable(route) && self.newest_frame.is_some()
    }

    pub fn focus(
        &mut self,
        route: Option<TabRoute>,
        send: impl FnOnce(Command) -> io::Result<()>,
    ) -> io::Result<()> {
        if route.is_none() {
            self.focus = None; // Blur immediately, even when the writer is busy.
        }
        if self.phase != Phase::Connected || route.is_some_and(|route| !self.ready(route)) {
            return Err(unavailable());
        }
        self.focus = None;
        let generation = self
            .focus_version
            .checked_add(1)
            .and_then(FocusGeneration::new)
            .ok_or_else(|| io::Error::other("AE02 tab focus identity exhausted"))?;
        self.focus_version = generation.get();
        let focus = Focus {
            generation,
            target: route.map(|route| route.surface.view),
        };
        send(Command::SetFocus(focus))?;
        if !self.focus_gate.request(Message {
            session: self.session,
            body: focus,
        }) {
            return Err(unavailable());
        }
        self.focus = Some(focus);
        self.waiting_focus = true;
        Ok(())
    }

    /// Caller supplies native web-content focus and hit-tested coordinates.
    pub fn input(
        &self,
        route: TabRoute,
        control: Control,
        send: impl FnOnce(Command) -> io::Result<()>,
    ) -> io::Result<()> {
        let focus = self
            .focus
            .filter(|_| self.ready(route))
            .ok_or_else(unavailable)?;
        let input = RoutedInput {
            surface: route.surface,
            focus: focus.generation,
            input: WebInput::new(control)?,
        };
        if !self.focus_gate.permits(self.session, &input) {
            return Err(unavailable());
        }
        send(Command::Input(input))
    }

    pub fn history(&self, route: TabRoute) -> HistoryAvailability {
        self.tabs[index(route.surface.view.slot)]
            .as_ref()
            .filter(|_| self.ready(route))
            .map_or(HistoryAvailability::Unknown, |tab| tab.history)
    }

    fn set_history(&mut self, route: TabRoute, value: HistoryAvailability) {
        self.tabs[index(route.surface.view.slot)]
            .as_mut()
            .unwrap()
            .history = value;
    }

    /// Retire the UI route on EOF/error, without claiming the child was reaped.
    pub fn disconnect(&mut self) {
        self.phase = Phase::Retired;
        self.waiting = None;
        self.tabs = [None, None];
        self.focus = None;
        self.waiting_focus = false;
        self.newest_frame = None;
        self.can_install = false;
        self.returning = None;
    }
}
