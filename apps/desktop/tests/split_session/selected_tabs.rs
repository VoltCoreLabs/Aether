//! Exercise the desktop adapter through the existing real AE02 pipe workers.
#[path = "selected_tabs/activation.rs"]
mod activation;

use super::*;
use browser_domain::{BrowserCommand, BrowserState, ProfileId, TabId, WindowId, WorkspaceId};
use render_bridge::split::{BuiltinPage, Focus, HistoryAvailability, PageEvent};
use split_session::{PipeMode, index};

#[path = "../../src/engine_session/tab_routes.rs"]
mod tab_routes;
use tab_routes::{TabAction, TabRoute, TabRoutes};

struct Script {
    rx: Receiver<Vec<u8>>,
    record: Cursor<Vec<u8>>,
}

impl Read for Script {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.record.read(out)?;
            if out.is_empty() || count != 0 {
                return Ok(count);
            }
            match self.rx.recv_timeout(WAIT) {
                Ok(record) => self.record = Cursor::new(record),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(0),
                Err(error) => return Err(io::Error::other(error)),
            }
        }
    }
}

struct Peer {
    id: SessionId,
    to_desktop: SyncSender<Vec<u8>>,
    to_host: Receiver<Vec<u8>>,
    pipe: SplitSession,
    credits: FrameCredits,
    cached: [Option<FrameKey>; 2],
}

impl Peer {
    fn new() -> Self {
        Self::with_mode(true)
    }

    fn with_mode(selected_tabs: bool) -> Self {
        let id = session(73);
        let (to_desktop, rx) = mpsc::sync_channel(1);
        let source = Script {
            rx,
            record: Cursor::new(hello(id)),
        };
        let (sink, to_host) = observed_writer(None);
        let pipe = SplitSession::with_pipes(
            PipeMode {
                session: id,
                selected_tabs,
            },
            source,
            sink,
            reaped,
        );
        assert_eq!(to_host.recv_timeout(WAIT).unwrap(), hello(id));
        assert!(matches!(
            pipe.notices.recv_blocking().unwrap(),
            Notice::Hello
        ));
        Self {
            id,
            to_desktop,
            to_host,
            pipe,
            credits: FrameCredits::new(id, NonZeroUsize::new(extent().rgba_bytes()).unwrap()),
            cached: [None, None],
        }
    }

    fn send(&self, command: Command) -> io::Result<()> {
        self.pipe.client.send(command)
    }

    fn command(&self) -> Command {
        let actual = commands(&self.to_host.recv_timeout(WAIT).unwrap(), self.id);
        let [command]: [Command; 1] = actual.try_into().unwrap();
        command
    }

    fn event(&self, routes: &mut TabRoutes, body: Event) -> io::Result<()> {
        let mut bytes = Vec::new();
        split::write_event(
            &mut bytes,
            &Message {
                session: self.id,
                body,
            },
        )
        .unwrap();
        self.to_desktop.send(bytes).unwrap();
        let Notice::Event(event) = self.pipe.notices.recv_blocking().unwrap() else {
            panic!("expected an AE02 event");
        };
        routes.event(event)
    }

    fn applied(&self, routes: &mut TabRoutes, request: RequestId) {
        self.event(routes, Event::Applied(request)).unwrap();
    }

    fn frame(&mut self, routes: &mut TabRoutes, surface: Surface, seq: u64) -> Option<TabRoute> {
        let key = FrameKey {
            session: self.id,
            tag: FrameTag {
                surface,
                sequence: FrameSequence::new(seq).unwrap(),
            },
        };
        let mut bytes = Vec::new();
        split::write_frame(
            &mut bytes,
            &mut self.credits,
            key,
            extent(),
            &vec![90; extent().rgba_bytes()],
        )
        .unwrap();
        self.to_desktop.send(bytes).unwrap();
        let Notice::Pixels(lease) = self.pipe.notices.recv_blocking().unwrap() else {
            panic!("expected a leased AE02 frame");
        };
        assert_eq!(self.to_host.try_recv(), Err(TryRecvError::Empty));
        let mut accepted = None;
        lease
            .transfer(|frame| {
                assert_eq!(frame.key(), key);
                routes.frame(frame, |route, pixels| {
                    assert_eq!(pixels.rgba()[0], 90);
                    accepted = Some(route);
                    Ok(())
                })
            })
            .unwrap();
        // An unpainted stale frame still releases the exact wire lease.
        let ack = self.command();
        assert_eq!(ack, Command::FrameAck(key.tag));
        assert!(self.credits.acknowledge(&Message {
            session: self.id,
            body: ack
        }));
        if accepted.is_some() {
            self.cached[index(surface.view.slot)] = Some(key);
        }
        accepted
    }

    fn finish(self, routes: &mut TabRoutes) {
        drop(self.to_desktop);
        self.pipe.joined.join().unwrap().into_result().unwrap();
        assert!(self.pipe.notices.recv_blocking().is_err());
        routes.disconnect();
    }
}

fn tab(id: u64) -> TabId {
    TabId::new(id).unwrap()
}

fn routes(peer: &Peer) -> TabRoutes {
    let mut state = BrowserState::default();
    let profile_id = ProfileId::new(1).unwrap();
    let workspace_id = WorkspaceId::new(1).unwrap();
    let window = WindowId::new(1).unwrap();
    for command in [
        BrowserCommand::CreateProfile {
            id: profile_id,
            name: "test".into(),
        },
        BrowserCommand::CreateWorkspace {
            id: workspace_id,
            profile_id,
            name: "test".into(),
        },
        BrowserCommand::OpenWindow {
            id: window,
            profile_id,
            workspace_id,
        },
        BrowserCommand::OpenTab {
            id: tab(1),
            window_id: window,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    TabRoutes::new(peer.id, state, window).unwrap()
}

fn opened(peer: &Peer, routes: &mut TabRoutes, id: TabId, slot: Slot) -> TabRoute {
    let Command::Change(request, Change::Open(view)) = peer.command() else {
        panic!("expected exact Open");
    };
    assert_eq!(view.slot, slot);
    assert!(routes.route(id).is_none());
    peer.applied(routes, request);
    let route = routes.route(id).unwrap();
    assert_eq!(route.surface().view, view);
    route
}

fn select(peer: &Peer, routes: &mut TabRoutes, route: TabRoute) -> RequestId {
    routes
        .dispatch(TabAction::Select(route), |command| peer.send(command))
        .unwrap();
    assert_ne!(routes.selected_tab(), Some(route.tab()));
    assert!(
        peer.cached
            .iter()
            .flatten()
            .all(|key| !routes.can_paint(*key))
    );
    let Command::Change(request, change) = peer.command() else {
        panic!("expected exact Select");
    };
    assert_eq!(change, Change::Select(route.surface().view));
    peer.applied(routes, request);
    assert_eq!(routes.selected_tab(), Some(route.tab()));
    request
}

fn focus(peer: &Peer, routes: &mut TabRoutes, route: TabRoute) -> Focus {
    routes
        .focus(Some(route), |command| peer.send(command))
        .unwrap();
    let Command::SetFocus(sent) = peer.command() else {
        panic!("expected exact Focus");
    };
    assert_eq!(sent.target, Some(route.surface().view));
    sent
}

fn history(peer: &Peer, routes: &mut TabRoutes, route: TabRoute) -> RequestId {
    routes
        .dispatch(TabAction::QueryHistory(route), |command| peer.send(command))
        .unwrap();
    let Command::QueryHistory(id, surface) = peer.command() else {
        panic!("expected exact QueryHistory");
    };
    assert_eq!(surface, route.surface());
    id
}

#[test]
fn old_a_after_select_applied_is_acked_but_never_installed_on_return() {
    let mut peer = Peer::new();
    let mut routes = routes(&peer);
    routes.hello(|command| peer.send(command)).unwrap();
    let a = opened(&peer, &mut routes, tab(1), Slot::A);
    assert!(routes.focus(Some(a), |command| peer.send(command)).is_err());
    assert_eq!(peer.frame(&mut routes, a.surface(), 1), Some(a));
    // The selected-tab option never turns into split or permits resize.
    let viewport = Viewport::new(extent(), 1.0).unwrap();
    let request = RequestId::new(1).unwrap();
    for change in [
        Change::SetSplit(true),
        Change::Resize(a.surface(), viewport),
    ] {
        assert_eq!(
            peer.send(Command::Change(request, change))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput,
        );
    }
    let cached_a = peer.cached[index(Slot::A)].unwrap();
    assert!(routes.can_paint(cached_a));
    let focus_a = focus(&peer, &mut routes, a);
    assert!(!routes.can_paint(cached_a));
    assert!(
        routes
            .input(a, Control::Text('a'), |command| peer.send(command))
            .is_err()
    );
    peer.event(&mut routes, Event::FocusConfirmed(focus_a))
        .unwrap();
    assert!(routes.can_paint(cached_a));
    routes
        .input(a, Control::Text('a'), |command| peer.send(command))
        .unwrap();
    assert!(matches!(peer.command(), Command::Input(input)
        if input.surface == a.surface() && input.focus == focus_a.generation));

    routes
        .dispatch(TabAction::Navigate(a, BuiltinPage::About), |command| {
            peer.send(command)
        })
        .unwrap();
    let Command::Navigate(nav, view, BuiltinPage::About) = peer.command() else {
        panic!("expected About in A");
    };
    assert_eq!(view, a.surface().view);
    peer.applied(&mut routes, nav);
    let request_a = history(&peer, &mut routes, a);
    let a_history = HistoryAvailability::Known {
        back: true,
        forward: false,
    };
    peer.event(
        &mut routes,
        Event::Page(PageEvent::history(request_a, a.surface(), a_history)),
    )
    .unwrap();
    assert_eq!(routes.history(a), a_history);

    routes
        .dispatch(TabAction::Open(tab(2)), |command| peer.send(command))
        .unwrap();
    let b = opened(&peer, &mut routes, tab(2), Slot::B);
    assert_eq!(routes.selected_tab(), Some(a.tab()));
    select(&peer, &mut routes, b);
    assert_eq!(peer.frame(&mut routes, b.surface(), 1), Some(b));
    let cached_b = peer.cached[index(Slot::B)].unwrap();
    let focus_b = focus(&peer, &mut routes, b);
    assert!(!routes.can_paint(cached_a));
    assert!(!routes.can_paint(cached_b));
    peer.event(&mut routes, Event::FocusConfirmed(focus_a))
        .unwrap();
    assert!(
        routes
            .input(b, Control::Text('b'), |command| peer.send(command))
            .is_err()
    );
    assert!(!routes.can_paint(cached_b)); // Late A confirmation did not unlock B.
    peer.event(&mut routes, Event::FocusConfirmed(focus_b))
        .unwrap();
    assert!(routes.can_paint(cached_b));
    assert!(
        routes
            .input(a, Control::Text('b'), |command| peer.send(command))
            .is_err()
    );
    routes
        .input(b, Control::Text('b'), |command| peer.send(command))
        .unwrap();
    assert!(matches!(peer.command(), Command::Input(input)
        if input.surface == b.surface() && input.focus == focus_b.generation));

    let request_b = history(&peer, &mut routes, b);
    peer.event(
        &mut routes,
        Event::Page(PageEvent::history(request_b, a.surface(), a_history)),
    )
    .unwrap();
    assert_eq!(routes.history(b), HistoryAvailability::Unknown);
    let b_history = HistoryAvailability::Known {
        back: false,
        forward: true,
    };
    peer.event(
        &mut routes,
        Event::Page(PageEvent::history(request_b, b.surface(), b_history)),
    )
    .unwrap();
    assert_eq!(routes.history(b), b_history);

    select(&peer, &mut routes, a);
    // This same-surface A frame advances the wire sequence but was queued
    // during the first activation. Applied does not order the host's lanes.
    assert_eq!(routes.selected_tab(), Some(tab(1)));
    assert_eq!(peer.cached[index(Slot::A)], Some(cached_a));
    assert!(
        !routes.can_paint(cached_a),
        "returning selection must show the placeholder despite the retained cache"
    );
    assert_eq!(peer.frame(&mut routes, a.surface(), 2), None);
    assert_eq!(peer.cached[index(Slot::A)], Some(cached_a));
    assert!(!routes.can_paint(cached_a));
    assert!(routes.focus(Some(a), |command| peer.send(command)).is_err());
    assert_eq!(routes.history(a), HistoryAvailability::Unknown);
    peer.finish(&mut routes);
}

#[test]
fn reopen_same_tab_id_rejects_old_view_even_after_the_new_select() {
    let mut peer = Peer::new();
    let mut routes = routes(&peer);
    routes.hello(|command| peer.send(command)).unwrap();
    let a = opened(&peer, &mut routes, tab(1), Slot::A);
    assert_eq!(peer.frame(&mut routes, a.surface(), 1), Some(a));

    routes
        .dispatch(TabAction::Open(tab(2)), |_| {
            Err(io::ErrorKind::WouldBlock.into())
        })
        .unwrap_err();
    assert!(routes.route(tab(2)).is_none());
    assert!(routes.browser().tab(tab(2)).is_none());
    routes
        .dispatch(TabAction::Open(tab(2)), |command| peer.send(command))
        .unwrap();
    let old_b = opened(&peer, &mut routes, tab(2), Slot::B);
    select(&peer, &mut routes, old_b);

    // Close before the selected B has ever returned a frame.
    routes
        .dispatch(TabAction::Close(old_b), |command| peer.send(command))
        .unwrap();
    let Command::Change(closed, Change::Close(view)) = peer.command() else {
        panic!("expected Close on the child, not a local fake close");
    };
    assert_eq!(view, old_b.surface().view);
    peer.applied(&mut routes, closed);
    assert_eq!(routes.selected_tab(), Some(a.tab()));
    assert!(routes.browser().tab(tab(2)).is_none());
    assert_eq!(peer.frame(&mut routes, old_b.surface(), 1), None);

    routes
        .dispatch(TabAction::Open(tab(2)), |command| peer.send(command))
        .unwrap();
    let b = opened(&peer, &mut routes, tab(2), Slot::B);
    assert_ne!(old_b, b);
    assert!(b.surface().view.generation > old_b.surface().view.generation);
    assert!(
        routes
            .dispatch(TabAction::Select(old_b), |command| peer.send(command))
            .is_err()
    );
    assert!(
        routes
            .dispatch(TabAction::Close(old_b), |command| peer.send(command))
            .is_err()
    );
    select(&peer, &mut routes, b);
    assert_eq!(peer.frame(&mut routes, old_b.surface(), 2), None);
    assert_eq!(peer.frame(&mut routes, b.surface(), 3), Some(b));
    let cached = peer.cached[index(Slot::B)].unwrap();
    assert!(routes.can_paint(cached));
    peer.finish(&mut routes);
    assert!(!routes.can_paint(cached)); // Physical cache survives transport EOF.
}
