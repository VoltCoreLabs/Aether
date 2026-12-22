//! Application-side activation receipts over the two production pipe workers.
use super::*;

fn id(n: u64) -> RequestId {
    RequestId::new(n).unwrap()
}

fn tag(route: TabRoute, seq: u64) -> FrameTag {
    FrameTag {
        surface: route.surface(),
        sequence: FrameSequence::new(seq).unwrap(),
    }
}

fn return_to_a() -> (Peer, TabRoutes, TabRoute, TabRoute, RequestId) {
    let mut peer = Peer::new();
    let mut routes = routes(&peer);
    routes.hello(|command| peer.send(command)).unwrap();
    let a = opened(&peer, &mut routes, tab(1), Slot::A);
    assert_eq!(peer.frame(&mut routes, a.surface(), 1), Some(a));
    routes
        .dispatch(TabAction::Open(tab(2)), |command| peer.send(command))
        .unwrap();
    let b = opened(&peer, &mut routes, tab(2), Slot::B);
    select(&peer, &mut routes, b);
    assert_eq!(peer.frame(&mut routes, b.surface(), 1), Some(b));
    let activation = select(&peer, &mut routes, a);
    (peer, routes, a, b, activation)
}

fn pull(peer: &Peer, routes: &mut TabRoutes, route: TabRoute, applied: RequestId) -> RequestId {
    routes
        .dispatch(TabAction::RequestActivationFrame(route), |command| {
            peer.send(command)
        })
        .unwrap();
    let Command::RequestActivationFrame {
        request,
        activation,
        target,
    } = peer.command()
    else {
        panic!("expected an activation observation");
    };
    assert_eq!((activation, target), (applied, route.surface()));
    assert!(request > applied);
    assert!(
        routes
            .dispatch(TabAction::RequestActivationFrame(route), |command| peer
                .send(command))
            .is_err()
    );
    assert_eq!(peer.to_host.try_recv(), Err(TryRecvError::Empty));
    request
}

fn prefix(session: SessionId, request: RequestId, activation: RequestId, tag: FrameTag) -> Vec<u8> {
    let mut bytes = vec![];
    split::write_event(
        &mut bytes,
        &Message {
            session,
            body: Event::Page(PageEvent::activation_frame(request, activation, tag)),
        },
    )
    .unwrap();
    bytes
}

fn pixels(session: SessionId, tag: FrameTag) -> Vec<u8> {
    let data = wire(session, &[(FrameKey { session, tag }, extent())]);
    data[hello(session).len()..].to_vec()
}

fn offer(
    peer: &Peer,
    routes: &mut TabRoutes,
    tag: FrameTag,
    request: RequestId,
    applied: RequestId,
) -> Option<FrameKey> {
    let mut bytes = prefix(peer.id, request, applied, tag);
    bytes.extend(pixels(peer.id, tag));
    peer.to_desktop.send(bytes).unwrap();
    let Notice::Pixels(lease) = peer.pipe.notices.recv_blocking().unwrap() else {
        panic!("prefix and pixels must arrive as one lease, not an ordinary event");
    };
    let mut installed = None;
    assert_eq!(peer.to_host.try_recv(), Err(TryRecvError::Empty));
    lease
        .transfer_selected(|receipt, frame| {
            assert!(receipt.is_some());
            assert_eq!(frame.key().tag, tag);
            routes.leased_frame(receipt, frame, |route, frame| {
                assert_eq!(route.surface(), tag.surface);
                assert_eq!(frame.rgba()[0], tag.surface.view.generation.get() as u8);
                assert_eq!(peer.to_host.try_recv(), Err(TryRecvError::Empty));
                installed = Some(frame.key());
                Ok(())
            })
        })
        .unwrap();
    assert_eq!(peer.command(), Command::FrameAck(tag));
    installed
}

#[test]
fn returning_selection_only_installs_the_issued_atomic_pair_once() {
    let (mut peer, mut routes, a, _, applied) = return_to_a();
    let first = peer.cached[index(Slot::A)].unwrap();
    assert!(offer(&peer, &mut routes, tag(a, 2), id(99), applied).is_none());
    let request = pull(&peer, &mut routes, a, applied);
    assert_eq!(peer.frame(&mut routes, a.surface(), 3), None);
    assert!(offer(&peer, &mut routes, tag(a, 4), id(99), applied).is_none());
    assert!(offer(&peer, &mut routes, tag(a, 5), request, id(99)).is_none());
    assert!(!routes.can_paint(first));
    assert!(routes.focus(Some(a), |command| peer.send(command)).is_err());
    let fenced = offer(&peer, &mut routes, tag(a, 6), request, applied).unwrap();
    assert!(routes.can_paint(fenced));
    assert!(offer(&peer, &mut routes, tag(a, 7), request, applied).is_none());
    assert!(routes.can_paint(fenced));
    assert_eq!(peer.frame(&mut routes, a.surface(), 8), Some(a));
    peer.finish(&mut routes);
}

#[test]
fn close_fallback_uses_its_own_ticket_and_reopened_tab_refuses_the_old_one() {
    let (mut peer, mut routes, old_a, b, applied) = return_to_a();
    let old = pull(&peer, &mut routes, old_a, applied);
    routes
        .dispatch(TabAction::Close(old_a), |command| peer.send(command))
        .unwrap();
    let Command::Change(closed, Change::Close(view)) = peer.command() else {
        panic!("expected close")
    };
    assert_eq!(view, old_a.surface().view);
    peer.applied(&mut routes, closed);
    assert_eq!(routes.selected_tab(), Some(b.tab()));
    let current = pull(&peer, &mut routes, b, closed);
    assert!(offer(&peer, &mut routes, tag(old_a, 2), old, applied).is_none());
    assert_eq!(peer.frame(&mut routes, b.surface(), 2), None);
    let restored = offer(&peer, &mut routes, tag(b, 3), current, closed).unwrap();
    assert!(routes.can_paint(restored));
    routes
        .dispatch(TabAction::Open(old_a.tab()), |command| peer.send(command))
        .unwrap();
    let new_a = opened(&peer, &mut routes, old_a.tab(), Slot::A);
    assert_ne!(old_a, new_a);
    select(&peer, &mut routes, new_a);
    assert!(offer(&peer, &mut routes, tag(old_a, 3), old, applied).is_none());
    assert_eq!(peer.frame(&mut routes, old_a.surface(), 4), None);
    assert_eq!(peer.frame(&mut routes, new_a.surface(), 5), Some(new_a));
    peer.finish(&mut routes);
}

#[test]
fn missing_truncated_interleaved_and_mismatched_f_never_release_prefix_or_ack() {
    let id0 = session(73);
    let a = key(id0, Slot::A).tag;
    let good = pixels(id0, a);
    let mut wrong_opening = a;
    wrong_opening.surface.view.generation = BindingGeneration::new(9).unwrap();
    let mut interleaved = vec![];
    split::write_event(
        &mut interleaved,
        &Message {
            session: id0,
            body: Event::Applied(id(5)),
        },
    )
    .unwrap();
    for (tail, kind) in [
        (vec![], io::ErrorKind::UnexpectedEof),
        (
            good[..good.len() - 1].to_vec(),
            io::ErrorKind::UnexpectedEof,
        ),
        (pixels(id0, wrong_opening), io::ErrorKind::InvalidData),
        (interleaved, io::ErrorKind::InvalidData),
        (pixels(session(74), a), io::ErrorKind::InvalidData),
    ] {
        let peer = Peer::new();
        let mut bytes = prefix(id0, id(3), id(2), a);
        bytes.extend(tail);
        peer.to_desktop.send(bytes).unwrap();
        drop(peer.to_desktop);
        let err = peer.pipe.joined.join().unwrap().into_result().unwrap_err();
        assert_eq!(err.kind(), kind);
        assert!(
            peer.pipe.notices.recv_blocking().is_err(),
            "no standalone prefix or pixels"
        );
        assert_eq!(
            peer.to_host.try_recv(),
            Err(TryRecvError::Disconnected),
            "no wire ACK"
        );
    }
}

#[test]
fn rejected_or_pending_topology_observation_never_opens_the_frame_gate() {
    let (mut peer, mut routes, a, b, applied) = return_to_a();
    let first = pull(&peer, &mut routes, a, applied);
    peer.event(&mut routes, Event::Rejected(first)).unwrap();
    assert_eq!(peer.frame(&mut routes, a.surface(), 2), None);
    let second = pull(&peer, &mut routes, a, applied);
    assert_ne!(first, second);

    // Closing a hidden B leaves A selected on the host. A response delivered
    // while the topology is unresolved cannot later become a cached image.
    routes
        .dispatch(TabAction::Close(b), |command| peer.send(command))
        .unwrap();
    let Command::Change(closed, Change::Close(view)) = peer.command() else {
        panic!("expected close")
    };
    assert_eq!(view, b.surface().view);
    assert!(offer(&peer, &mut routes, tag(a, 3), second, applied).is_none());
    peer.applied(&mut routes, closed);
    assert_eq!(peer.frame(&mut routes, a.surface(), 4), None);
    let third = pull(&peer, &mut routes, a, applied);
    assert!(offer(&peer, &mut routes, tag(a, 5), second, applied).is_none());
    assert!(offer(&peer, &mut routes, tag(a, 6), third, applied).is_some());
    peer.finish(&mut routes);
}

#[test]
fn preview_or_the_generic_consumer_cannot_install_or_ack_an_activation_lease() {
    for selected_tabs in [false, true] {
        let peer = Peer::with_mode(selected_tabs);
        let tag = key(peer.id, Slot::A).tag;
        if !selected_tabs {
            assert_eq!(
                peer.send(Command::RequestActivationFrame {
                    request: id(3),
                    activation: id(2),
                    target: tag.surface,
                })
                .unwrap_err()
                .kind(),
                io::ErrorKind::InvalidInput
            );
        }
        let mut bytes = prefix(peer.id, id(3), id(2), tag);
        bytes.extend(pixels(peer.id, tag));
        peer.to_desktop.send(bytes).unwrap();
        drop(peer.to_desktop);
        let error = if selected_tabs {
            let Notice::Pixels(lease) = peer.pipe.notices.recv_blocking().unwrap() else {
                panic!("expected lease")
            };
            assert_eq!(
                lease
                    .transfer(|_| panic!("generic renderer used"))
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
            io::ErrorKind::BrokenPipe
        } else {
            io::ErrorKind::InvalidData
        };
        assert_eq!(
            peer.pipe
                .joined
                .join()
                .unwrap()
                .into_result()
                .unwrap_err()
                .kind(),
            error
        );
        assert!(peer.pipe.notices.recv_blocking().is_err());
        assert_eq!(peer.to_host.try_recv(), Err(TryRecvError::Disconnected));
    }
}

#[test]
fn an_open_pipe_that_never_finishes_its_activation_frame_triggers_cleanup() {
    // The writer has published the prefix but keeps stdout open indefinitely.
    // The scripted finish hook models closing the owned pipe, not an OS reap.
    let id0 = session(73);
    let (release, stalled) = mpsc::sync_channel(1);
    let mut bytes = hello(id0);
    bytes.extend(prefix(id0, id(3), id(2), key(id0, Slot::A).tag));
    struct Stalled {
        bytes: Cursor<Vec<u8>>,
        release: Option<Receiver<()>>,
    }
    impl Read for Stalled {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let count = self.bytes.read(out)?;
            if count == 0
                && let Some(release) = self.release.take()
            {
                release
                    .recv_timeout(Duration::from_secs(10))
                    .map_err(io::Error::other)?;
            }
            Ok(count)
        }
    }
    let (sink, flushes) = observed_writer(None);
    let pipe = SplitSession::with_pipes(
        PipeMode {
            session: id0,
            selected_tabs: true,
        },
        Stalled {
            bytes: Cursor::new(bytes),
            release: Some(stalled),
        },
        sink,
        move || {
            let _ = release.send(());
            reaped()
        },
    );
    assert_eq!(flushes.recv_timeout(WAIT).unwrap(), hello(id0));
    assert!(matches!(
        pipe.notices.recv_blocking().unwrap(),
        Notice::Hello
    ));
    let stopped = pipe.joined.join().unwrap();
    assert!(matches!(
        &stopped.reap,
        Reap::Reaped {
            after_deadline: false,
            ..
        }
    ));
    let error = stopped.into_result().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(
        error.to_string(),
        "AE02 activation payload deadline expired"
    );
    assert!(pipe.notices.recv_blocking().is_err());
    assert_eq!(flushes.try_recv(), Err(TryRecvError::Disconnected));
}
