use render_bridge::control::Control;
use render_bridge::split::HistoryDirection;
use render_bridge::split::{
    self, BindingGeneration, Change, Command, Event, Extent, Focus, FocusGate, FocusGeneration,
    FrameCredits, FrameKey, FrameSequence, FrameTag, HostPacket, Message, PageEvent, PageField,
    RequestId, RoutedInput, SessionId, SizeGeneration, Slot, Surface, View, Viewport, WebInput,
};
use std::io::{Cursor, ErrorKind};
use std::num::NonZeroUsize;
use std::sync::mpsc::TrySendError;

fn id(number: u64) -> SessionId {
    SessionId::new(number).unwrap()
}

fn view(slot: Slot, generation: u64) -> View {
    View {
        slot,
        generation: BindingGeneration::new(generation).unwrap(),
    }
}

fn surface(view: View, size: u64) -> Surface {
    Surface {
        view,
        size: SizeGeneration::new(size).unwrap(),
    }
}

fn key(session: SessionId, surface: Surface, seq: u64) -> FrameKey {
    FrameKey {
        session,
        tag: FrameTag {
            surface,
            sequence: FrameSequence::new(seq).unwrap(),
        },
    }
}

fn message<T>(session: SessionId, body: T) -> Message<T> {
    Message { session, body }
}

fn focus(number: u64, target: Option<View>) -> Focus {
    Focus {
        generation: FocusGeneration::new(number).unwrap(),
        target,
    }
}

fn credits(session: SessionId, bytes: usize) -> FrameCredits {
    FrameCredits::new(session, NonZeroUsize::new(bytes).unwrap())
}

#[test]
fn the_opt_in_handshake_cannot_replace_the_legacy_fixture() {
    // Literal AE01 fixture: its existing marker, event framing and BGRA conversion.
    let old = b"AE01\nE\x02\0\0\0okF\x0c\0\0\0\x01\0\0\0\x01\0\0\0\x0a\x14\x1e\xff";
    let mut legacy = &old[..];
    render_bridge::handshake(&mut legacy).unwrap();
    assert!(matches!(render_bridge::read_packet(&mut legacy).unwrap(),
        render_bridge::Packet::Event(text) if text == "ok"));
    assert!(matches!(render_bridge::read_packet(&mut legacy).unwrap(),
        render_bridge::Packet::Frame { width: 1, height: 1, rgba } if rgba == [30, 20, 10, 255]));
    assert!(legacy.is_empty());
    assert_eq!(
        split::read_hello(&mut &old[..]).unwrap_err().kind(),
        ErrorKind::InvalidData
    );

    let mut wire = Vec::new();
    split::write_hello(&mut wire, id(7)).unwrap();
    assert_eq!(&wire, b"AE02\n\x07\0\0\0\0\0\0\0");
    assert_eq!(split::read_hello(&mut wire.as_slice()).unwrap(), id(7));
    assert!(render_bridge::handshake(&mut wire.as_slice()).is_err());
    assert_eq!(
        split::read_hello(&mut &wire[..wire.len() - 1])
            .unwrap_err()
            .kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn commands_round_trip_with_exact_routes_and_request_ids() {
    let a = view(Slot::A, 4);
    let b = view(Slot::B, 8);
    let target = surface(b, 23);
    let route = focus(5, Some(b));
    let viewport = Viewport::new(Extent::new(720, 440).unwrap(), 1.25).unwrap();
    let mut cases: Vec<Command> = [
        Change::Open(a),
        Change::Open(b),
        Change::SetSplit(true),
        Change::Select(b),
        Change::Resize(target, viewport),
        Change::Close(b),
        Change::SetSplit(false),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, change)| Command::Change(RequestId::new(index as u64 + 1).unwrap(), change))
    .collect();
    cases.push(Command::SetFocus(route));
    cases.push(Command::SetFocus(focus(6, None)));
    cases.push(Command::FrameAck(key(id(7), target, 11).tag));
    for action in [
        Control::Pointer(b'D', 17., 21.5, 0.),
        Control::Pointer(b'W', 10., 4., -24.),
        Control::Text('日'),
        Control::Enter,
        Control::Backspace,
        Control::ArrowLeft,
        Control::ArrowRight,
        Control::Delete,
    ] {
        cases.push(Command::Input(RoutedInput {
            surface: target,
            focus: route.generation,
            input: WebInput::new(action).unwrap(),
        }));
    }

    let mut wire = Vec::new();
    split::write_hello(&mut wire, id(7)).unwrap();
    for body in &cases {
        split::write_command(&mut wire, &message(id(7), body.clone())).unwrap();
    }
    let mut stream = wire.as_slice();
    let session = split::read_hello(&mut stream).unwrap();
    for body in cases {
        assert_eq!(
            split::read_command(&mut stream, session).unwrap(),
            Some(message(id(7), body))
        );
    }
    assert!(split::read_command(&mut stream, session).unwrap().is_none());
    assert!(WebInput::new(Control::Resize(720, 440, 1.)).is_err());
    assert!(WebInput::new(Control::Focus(true)).is_err());
    assert!(Viewport::new(Extent::new(2, 1).unwrap(), 0.25).is_none());
    assert!(Extent::new(0, 1).is_none());
    assert!(Extent::new(4097, 1).is_none());
}

#[test]
fn reload_has_its_own_fixed_wire_tag_and_exact_requested_view() {
    let sid = id(7);
    let body = Command::Change(
        RequestId::new(31).unwrap(),
        Change::Reload(view(Slot::B, 9)),
    );
    let request = message(sid, body);
    let mut wire = Vec::new();
    split::write_command(&mut wire, &request).unwrap();
    assert_eq!(&wire[..5], b"l\x11\0\0\0");
    let mut stream = &wire[..];
    assert_eq!(
        split::read_command(&mut stream, sid).unwrap(),
        Some(request)
    );
    assert!(stream.is_empty());
    wire[1] += 1;
    wire.push(0);
    assert!(split::read_command(&mut &wire[..], sid).is_err());
}

#[test]
fn page_zoom_is_bounded_and_uses_the_exact_ordered_surface() {
    let session = id(7);
    let target = surface(view(Slot::B, 9), 3);
    let request = |percent: u16| {
        message(
            session,
            Command::Change(
                RequestId::new(31).unwrap(),
                Change::PageZoom(target, percent),
            ),
        )
    };

    for percent in [50, 150, 300] {
        let mut wire = Vec::new();
        split::write_command(&mut wire, &request(percent)).unwrap();
        assert_eq!(&wire[..5], b"z\x1b\0\0\0");
        assert_eq!(&wire[wire.len() - 2..], &percent.to_le_bytes());
        let mut stream = wire.as_slice();
        assert_eq!(
            split::read_command(&mut stream, session).unwrap(),
            Some(request(percent))
        );
        assert!(stream.is_empty());
        assert!(split::read_command(&mut wire.as_slice(), id(8)).is_err());

        let mut invalid = wire.clone();
        let offset = invalid.len() - 2;
        invalid[offset..].copy_from_slice(&301_u16.to_le_bytes());
        assert!(split::read_command(&mut invalid.as_slice(), session).is_err());
        wire[1] += 1;
        wire.push(0);
        assert!(split::read_command(&mut wire.as_slice(), session).is_err());
    }
    for percent in [49, 301] {
        let mut wire = Vec::new();
        assert_eq!(
            split::write_command(&mut wire, &request(percent))
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert!(wire.is_empty());
    }
    assert!(WebInput::new(Control::PageZoom(150)).is_err());
}

#[test]
fn history_requests_round_trip_for_exact_views() {
    let sid = id(7);
    for (direction, slot, kind) in [
        (HistoryDirection::Back, Slot::A, 0),
        (HistoryDirection::Forward, Slot::B, 1),
    ] {
        let request = message(
            sid,
            Command::History(RequestId::new(31).unwrap(), view(slot, 9), direction),
        );
        let mut wire = Vec::new();
        split::write_command(&mut wire, &request).unwrap();
        assert_eq!(&wire[..5], b"h\x12\0\0\0");
        assert_eq!(wire.last(), Some(&kind));
        let mut stream = &wire[..];
        assert_eq!(
            split::read_command(&mut stream, sid).unwrap(),
            Some(request)
        );
        assert!(stream.is_empty());
    }
}

#[test]
fn builtin_navigation_has_only_a_closed_page_discriminant_and_exact_view() {
    let sid = id(7);
    for (page, slot, kind) in [
        (split::BuiltinPage::Start, Slot::A, 0),
        (split::BuiltinPage::About, Slot::B, 1),
    ] {
        let request = message(
            sid,
            Command::Navigate(RequestId::new(32).unwrap(), view(slot, 9), page),
        );
        let mut wire = Vec::new();
        split::write_command(&mut wire, &request).unwrap();
        assert_eq!(&wire[..5], b"n\x12\0\0\0");
        assert_eq!(wire.last(), Some(&kind));
        let mut stream = &wire[..];
        assert_eq!(
            split::read_command(&mut stream, sid).unwrap(),
            Some(request)
        );
        assert!(stream.is_empty());

        // An unknown page or extra body byte is never interpreted as a route.
        let mut unknown = wire.clone();
        *unknown.last_mut().unwrap() = 2;
        assert!(split::read_command(&mut &unknown[..], sid).is_err());
        wire[1] += 1;
        wire.push(0);
        assert!(split::read_command(&mut &wire[..], sid).is_err());
    }
}

#[test]
fn tracked_traversal_is_solicited_typed_and_not_a_document_commit() {
    use split::TraversalState::*;
    let (session, request, view) = (id(3), RequestId::new(8).unwrap(), view(Slot::A, 4));
    let command = message(
        session,
        Command::TraverseAndReport(request, view, HistoryDirection::Back),
    );
    let mut wire = vec![];
    split::write_command(&mut wire, &command).unwrap();
    assert_eq!(wire[0], b't');
    assert_eq!(
        split::read_command(&mut wire.as_slice(), session).unwrap(),
        Some(command)
    );
    assert!(split::read_command(&mut wire.as_slice(), id(4)).is_err());
    *wire.last_mut().unwrap() = 7;
    assert!(split::read_command(&mut wire.as_slice(), session).is_err());
    for state in [Processed, Retired, Unconfirmed] {
        let page = PageEvent::traversal(view, request, state);
        assert!(PageEvent::new(view, page.field, String::new()).is_err());
        let reply = message(session, Event::Page(page));
        let mut wire = vec![];
        split::write_event(&mut wire, &reply).unwrap();
        assert!(
            matches!(split::read_host_packet(&mut wire.as_slice(), &mut credits(session,4)),
            Ok(Some(HostPacket::Event(m))) if m==reply)
        );
        assert!(split::read_host_packet(&mut wire.as_slice(), &mut credits(id(4), 4)).is_err());
        *wire.last_mut().unwrap() = 0xff;
        assert!(split::read_host_packet(&mut wire.as_slice(), &mut credits(session, 4)).is_err());
    }
}

#[test]
fn query_history_uses_the_exact_surface_and_a_typed_report_not_text() {
    use split::HistoryAvailability::{Known, Unknown};

    let session = id(7);
    let request = RequestId::new(33).unwrap();
    let target = surface(view(Slot::B, 9), 3);
    let command = message(session, Command::QueryHistory(request, target));
    let mut wire = Vec::new();
    split::write_command(&mut wire, &command).unwrap();
    assert_eq!(&wire[..5], b"q\x19\0\0\0");
    assert_eq!(
        split::read_command(&mut wire.as_slice(), session).unwrap(),
        Some(command)
    );
    assert!(split::read_command(&mut wire.as_slice(), id(8)).is_err());

    for state in [
        Unknown,
        Known {
            back: false,
            forward: false,
        },
        Known {
            back: true,
            forward: false,
        },
        Known {
            back: false,
            forward: true,
        },
        Known {
            back: true,
            forward: true,
        },
    ] {
        let page = PageEvent::history(request, target, state);
        assert!(page.text().is_empty());
        assert!(PageEvent::new(page.view, page.field, "do not overload text".into()).is_err());
        let report = message(session, Event::Page(page));
        let mut wire = Vec::new();
        split::write_event(&mut wire, &report).unwrap();
        assert_eq!(&wire[..5], b"E\x1b\0\0\0");
        assert_eq!(wire[22], 5);
        assert!(
            matches!(split::read_host_packet(&mut wire.as_slice(), &mut credits(session, 4)),
            Ok(Some(HostPacket::Event(message))) if message == report)
        );
        assert!(split::read_host_packet(&mut wire.as_slice(), &mut credits(id(8), 4)).is_err());
        let mut excess = wire.clone();
        excess[1] += 1;
        excess.push(0);
        assert!(split::read_host_packet(&mut excess.as_slice(), &mut credits(session, 4)).is_err());
        *wire.last_mut().unwrap() = 5;
        assert!(split::read_host_packet(&mut wire.as_slice(), &mut credits(session, 4)).is_err());
    }

    let title = PageEvent::new(target.view, PageField::Title, "ok".into()).unwrap();
    let mut relabelled = title.clone();
    relabelled.field = PageEvent::history(request, target, Unknown).field;
    assert!(
        split::write_event(&mut Vec::new(), &message(session, Event::Page(relabelled)),).is_err()
    );
    let mut former = Vec::new();
    split::write_event(&mut former, &message(session, Event::Page(title))).unwrap();
    assert_eq!(
        former,
        b"E\x0c\0\0\0\x07\0\0\0\0\0\0\0\x02\x09\0\0\0\0\0\0\0\x01ok"
    );
}

#[test]
fn host_events_and_packed_rgba_share_the_opt_in_stream() {
    let sid = id(7);
    let extent = Extent::new(2, 1).unwrap();
    let a = view(Slot::A, 4);
    let frame = key(sid, surface(a, 2), 5);
    let request = RequestId::new(12).unwrap();
    let events = [
        Event::Applied(request),
        Event::Rejected(request),
        Event::FocusConfirmed(focus(9, Some(a))),
        Event::FocusConfirmed(focus(10, None)),
        Event::FocusRejected(FocusGeneration::new(10).unwrap()),
        Event::Page(PageEvent::new(a, PageField::Title, "Страница A".into()).unwrap()),
        Event::Page(PageEvent::new(a, PageField::Url, "http://127.0.0.1:8080/".into()).unwrap()),
    ];
    let pixels = [12, 34, 56, 255, 87, 65, 43, 255];
    let mut wire = Vec::new();
    let peer = key(sid, surface(view(Slot::B, 8), 3), 1);
    let peer_extent = Extent::new(1, 1).unwrap();
    let peer_pixels = [98, 76, 54, 255];
    let capacity = pixels.len() + peer_pixels.len();
    let mut sender = credits(sid, capacity);
    split::write_event(&mut wire, &message(sid, events[0].clone())).unwrap();
    split::write_frame(&mut wire, &mut sender, frame, extent, &pixels).unwrap();
    split::write_frame(&mut wire, &mut sender, peer, peer_extent, &peer_pixels).unwrap();
    assert_eq!(sender.in_flight_bytes(), capacity);
    for event in &events[1..] {
        split::write_event(&mut wire, &message(sid, event.clone())).unwrap();
    }

    let mut stream = wire.as_slice();
    let mut receiver = credits(sid, capacity);
    assert!(matches!(
        split::read_host_packet(&mut stream, &mut receiver).unwrap(),
        Some(HostPacket::Event(msg)) if msg == message(sid, events[0].clone())
    ));
    let Some(HostPacket::Frame(received)) =
        split::read_host_packet(&mut stream, &mut receiver).unwrap()
    else {
        panic!("expected an AE02 frame");
    };
    assert_eq!(received.key(), frame);
    assert_eq!(received.extent(), extent);
    assert_eq!(received.rgba(), pixels);
    assert_eq!(receiver.in_flight_bytes(), pixels.len());
    let Some(HostPacket::Frame(other)) =
        split::read_host_packet(&mut stream, &mut receiver).unwrap()
    else {
        panic!("expected the second slot's AE02 frame");
    };
    assert_eq!(other.key(), peer);
    assert_eq!(other.extent(), peer_extent);
    assert_eq!(other.rgba(), peer_pixels);
    assert_eq!(receiver.in_flight_bytes(), capacity);
    drop(received);
    let ack = message(sid, Command::FrameAck(frame.tag));
    assert!(receiver.acknowledge(&ack));
    assert!(sender.acknowledge(&ack));
    assert_eq!(receiver.in_flight_bytes(), peer_pixels.len());
    drop(other);
    let ack = message(sid, Command::FrameAck(peer.tag));
    assert!(receiver.acknowledge(&ack));
    assert!(sender.acknowledge(&ack));
    assert_eq!(receiver.in_flight_bytes(), 0);
    for event in &events[1..] {
        assert!(matches!(
            split::read_host_packet(&mut stream, &mut receiver).unwrap(),
            Some(HostPacket::Event(msg)) if msg == message(sid, event.clone())
        ));
    }
    assert!(
        split::read_host_packet(&mut stream, &mut receiver)
            .unwrap()
            .is_none()
    );
}

#[test]
fn partial_or_inconsistent_records_fail_without_committing_credit() {
    let sid = id(12);
    let frame = key(sid, surface(view(Slot::A, 1), 2), 1);
    let extent = Extent::new(2, 1).unwrap();
    let mut sender = credits(sid, 8);
    let mut wire = Vec::new();
    assert_eq!(
        split::write_frame(&mut wire, &mut sender, frame, extent, &[10; 4])
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidInput
    );
    assert!(wire.is_empty());
    assert_eq!(sender.in_flight_bytes(), 0);
    split::write_frame(&mut wire, &mut sender, frame, extent, &[10; 8]).unwrap();

    let mut receiver = credits(sid, 8);
    for end in [2, wire.len() - 1] {
        assert_eq!(
            split::read_host_packet(&mut &wire[..end], &mut receiver)
                .unwrap_err()
                .kind(),
            ErrorKind::UnexpectedEof
        );
        assert_eq!(receiver.in_flight_bytes(), 0);
    }

    // Ordinary 2×1 data whose recorded dimensions indicate 1×1 instead.
    let mut inconsistent = wire.clone();
    let metadata_end = inconsistent.len() - 8;
    inconsistent[metadata_end - 8..metadata_end - 4].copy_from_slice(&1u32.to_le_bytes());
    let mut mismatch = Cursor::new(inconsistent);
    assert_eq!(
        split::read_host_packet(&mut mismatch, &mut receiver)
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(
        mismatch.position(),
        metadata_end as u64,
        "did not read RGBA"
    );
    assert_eq!(receiver.in_flight_bytes(), 0);
    assert!(matches!(
        split::read_host_packet(&mut wire.as_slice(), &mut receiver).unwrap(),
        Some(HostPacket::Frame(_))
    ));

    let command = message(
        sid,
        Command::Input(RoutedInput {
            surface: frame.tag.surface,
            focus: FocusGeneration::new(1).unwrap(),
            input: WebInput::new(Control::Text('a')).unwrap(),
        }),
    );
    let mut control = Vec::new();
    split::write_command(&mut control, &command).unwrap();
    assert_eq!(
        split::read_command(&mut &control[..control.len() - 1], sid)
            .unwrap_err()
            .kind(),
        ErrorKind::UnexpectedEof
    );
    assert_eq!(
        split::read_command(&mut control.as_slice(), id(13))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );
    assert!(PageEvent::new(view(Slot::A, 1), PageField::Title, "x".repeat(4097)).is_err());
}

#[test]
fn two_slot_budget_requires_exact_ack_and_rejects_replayed_sequence() {
    let sid = id(12);
    let mut budget = credits(sid, 12);
    let a = surface(view(Slot::A, 1), 1);
    let b = surface(view(Slot::B, 1), 1);
    let a1 = key(sid, a, 1);
    let b1 = key(sid, b, 1);
    let width_two = Extent::new(2, 1).unwrap();
    let one = Extent::new(1, 1).unwrap();

    budget.reserve(a1, width_two).unwrap();
    assert!(budget.reserve(b1, width_two).is_err()); // 8 + 8 exceeds 12.
    budget.reserve(b1, one).unwrap();
    assert_eq!(budget.in_flight_bytes(), 12);
    assert!(budget.reserve(key(sid, a, 2), one).is_err());

    let resized = key(sid, surface(a.view, 2), 2);
    let replaced = key(sid, surface(view(Slot::A, 2), 1), 2);
    for ack in [
        message(id(13), Command::FrameAck(a1.tag)),
        message(sid, Command::FrameAck(resized.tag)),
        message(sid, Command::FrameAck(replaced.tag)),
    ] {
        assert!(!budget.acknowledge(&ack));
    }
    assert_eq!(budget.in_flight_bytes(), 12);
    assert!(budget.acknowledge(&message(sid, Command::FrameAck(a1.tag))));
    assert!(!budget.acknowledge(&message(sid, Command::FrameAck(a1.tag))));
    assert!(budget.reserve(a1, one).is_err());
    budget.reserve(resized, width_two).unwrap();
    assert!(!budget.acknowledge(&message(sid, Command::FrameAck(a1.tag))));
    assert_eq!(budget.in_flight_bytes(), 12);
}

#[test]
fn decoder_checks_the_shared_limit_before_reading_rgba() {
    let sid = id(12);
    let extent = Extent::new(2, 1).unwrap();
    let a = key(sid, surface(view(Slot::A, 1), 1), 1);
    let b = key(sid, surface(view(Slot::B, 1), 1), 1);
    let mut bytes = Vec::new();
    split::write_frame(&mut bytes, &mut credits(sid, 8), b, extent, &[5; 8]).unwrap();

    let mut receiver = credits(sid, 12);
    receiver.reserve(a, extent).unwrap();
    let meta_bytes = (bytes.len() - 8) as u64;
    let mut stream = Cursor::new(bytes);
    assert!(split::read_host_packet(&mut stream, &mut receiver).is_err());
    assert_eq!(stream.position(), meta_bytes);
    assert_eq!(receiver.in_flight_bytes(), 8);
}

#[test]
fn only_the_latest_exact_focus_confirmation_permits_input() {
    let sid = id(12);
    let a = view(Slot::A, 2);
    let b = view(Slot::B, 3);
    let a1 = focus(1, Some(a));
    let b2 = focus(2, Some(b));
    let a3 = focus(3, Some(a));
    let mut gate = FocusGate::new(sid);
    let input = |confirmed: Focus, view| RoutedInput {
        surface: surface(view, 8),
        focus: confirmed.generation,
        input: WebInput::new(Control::Text('я')).unwrap(),
    };
    assert!(gate.request(message(sid, a1)));
    assert!(!gate.permits(sid, &input(a1, a)));
    assert!(gate.reply(&message(sid, Event::FocusConfirmed(a1))));
    assert!(gate.permits(sid, &input(a1, a)));
    assert!(!gate.permits(id(13), &input(a1, a)));
    assert!(gate.request(message(sid, b2)));
    assert!(gate.request(message(sid, a3)));
    assert!(!gate.reply(&message(sid, Event::FocusConfirmed(b2))));
    assert!(!gate.reply(&message(id(13), Event::FocusConfirmed(a3))));
    assert!(!gate.reply(&message(sid, Event::FocusConfirmed(focus(3, Some(b))))));
    assert!(!gate.permits(sid, &input(a1, a)));
    assert!(gate.reply(&message(sid, Event::FocusConfirmed(a3))));
    assert!(!gate.permits(sid, &input(a3, view(Slot::A, 9))));
    assert!(gate.permits(sid, &input(a3, a)));
    let defocus = focus(4, None);
    assert!(gate.request(message(sid, defocus)));
    assert!(gate.reply(&message(sid, Event::FocusConfirmed(defocus))));
    assert!(!gate.permits(sid, &input(a3, a)));
    assert!(!gate.request(message(sid, a1)));
    let again = focus(5, Some(a));
    assert!(gate.request(message(sid, again)));
    assert!(gate.reply(&message(sid, Event::FocusRejected(again.generation))));
    assert!(!gate.permits(sid, &input(again, a)));
}

#[test]
fn control_and_event_queues_backpressure_without_losing_the_rejected_message() {
    let sid = id(12);
    let (control, rx) = split::command_channel(NonZeroUsize::MIN);
    let first = message(sid, Command::SetFocus(focus(1, Some(view(Slot::A, 1)))));
    let later = message(sid, Command::SetFocus(focus(2, None)));
    control.try_send(first.clone()).unwrap();
    let Err(TrySendError::Full(held)) = control.try_send(later.clone()) else {
        panic!("second command must wait");
    };
    assert_eq!(held, later);
    assert_eq!(rx.recv().unwrap(), first);
    control.try_send(held).unwrap();
    assert_eq!(rx.recv().unwrap(), later);

    let (events, rx) = split::event_channel(NonZeroUsize::MIN);
    let first = message(sid, Event::FocusConfirmed(focus(1, Some(view(Slot::A, 1)))));
    let later = message(sid, Event::FocusConfirmed(focus(2, None)));
    events.try_send(first.clone()).unwrap();
    let Err(TrySendError::Full(held)) = events.try_send(later.clone()) else {
        panic!("second event must wait");
    };
    assert_eq!(held, later);
    assert_eq!(rx.recv().unwrap(), first);
    events.try_send(held).unwrap();
    assert_eq!(rx.recv().unwrap(), later);
}

#[test]
fn activation_query_has_exact_route_and_compound_frame() {
    let session = id(7);
    let target = surface(view(Slot::A, 4), 2);
    let request = RequestId::new(12).unwrap();
    let activation = RequestId::new(11).unwrap();
    let command = message(
        session,
        Command::RequestActivationFrame {
            request,
            activation,
            target,
        },
    );
    let mut wire = Vec::new();
    split::write_command(&mut wire, &command).unwrap();
    assert_eq!(&wire[..5], b"v\x21\0\0\0");
    assert_eq!(
        split::read_command(&mut wire.as_slice(), session).unwrap(),
        Some(command)
    );
    assert_eq!(
        split::read_command(&mut wire.as_slice(), id(8))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidData
    );

    let frame = key(session, target, 8);
    let event = message(
        session,
        Event::Page(PageEvent::activation_frame(request, activation, frame.tag)),
    );
    let mut prefix = Vec::new();
    split::write_event(&mut prefix, &event).unwrap();
    assert_eq!(&prefix[..5], b"E\x2a\0\0\0");
    let extent = Extent::new(1, 1).unwrap();
    let encode = |key| {
        let mut bytes = prefix.clone();
        split::write_frame(
            &mut bytes,
            &mut credits(session, 4),
            key,
            extent,
            &[1, 2, 3, 255],
        )
        .unwrap();
        bytes
    };
    let bytes = encode(frame);
    for (wire, expected_error) in [
        (bytes.as_slice(), None),
        (&bytes[..bytes.len() - 1], Some(ErrorKind::UnexpectedEof)),
        (prefix.as_slice(), Some(ErrorKind::UnexpectedEof)),
    ] {
        let mut wire = wire;
        let mut credits = credits(session, 4);
        let Some(HostPacket::Event(received)) =
            split::read_host_packet(&mut wire, &mut credits).unwrap()
        else {
            panic!("expected the typed prefix");
        };
        assert_eq!(received, event);
        let pixels = split::read_activation_pixels(&mut wire, &mut credits, &received);
        if let Some(expected) = expected_error {
            assert_eq!(pixels.unwrap_err().kind(), expected);
        } else {
            assert_eq!(pixels.unwrap().key(), frame);
            assert!(wire.is_empty());
            assert!(credits.acknowledge(&message(session, Command::FrameAck(frame.tag))));
        }
    }

    let wrong = encode(key(session, target, 9));
    let mut unrelated = prefix.clone();
    split::write_event(
        &mut unrelated,
        &message(session, Event::Applied(activation)),
    )
    .unwrap();
    for bytes in [wrong, unrelated] {
        let mut wire = &bytes[prefix.len()..];
        assert_eq!(
            split::read_activation_pixels(&mut wire, &mut credits(session, 4), &event)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
    }
}
