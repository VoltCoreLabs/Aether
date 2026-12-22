//! Exercise the real AE02 transport with scripted pipes, without GPUI or Servo.
#[allow(dead_code, reason = "The scripted tests do not spawn an OS child")]
#[path = "../src/engine_session/split_session.rs"]
mod split_session;

#[path = "split_session/selected_tabs.rs"]
mod selected_tabs;

use render_bridge::{
    control::Control,
    split::{
        self, BindingGeneration, Change, Command, Event, Extent, FocusGeneration, FrameCredits,
        FrameKey, FrameSequence, FrameTag, Message, RequestId, RoutedInput, SessionId,
        SizeGeneration, Slot, Surface, View, Viewport, WebInput,
    },
};
use split_session::{HEIGHT, LANE_CAPACITY, Notice, Reap, SplitSession, WIDTH, surface};
use std::{
    io::{self, Cursor, Read, Write},
    num::NonZeroUsize,
    process::ExitStatus,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    time::Duration,
};

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(windows)]
use std::os::windows::process::ExitStatusExt;

const WAIT: Duration = Duration::from_secs(3);

fn session(id: u64) -> SessionId {
    SessionId::new(id).unwrap()
}

fn extent() -> Extent {
    Extent::new(WIDTH, HEIGHT).unwrap()
}

fn key(session: SessionId, slot: Slot) -> FrameKey {
    FrameKey {
        session,
        tag: FrameTag {
            surface: surface(slot),
            sequence: FrameSequence::new(1).unwrap(),
        },
    }
}

fn hello(id: SessionId) -> Vec<u8> {
    let mut bytes = Vec::new();
    split::write_hello(&mut bytes, id).unwrap();
    bytes
}

fn wire(id: SessionId, frames: &[(FrameKey, Extent)]) -> Vec<u8> {
    let mut bytes = hello(id);
    let mut credits = FrameCredits::new(id, NonZeroUsize::new(2 * extent().rgba_bytes()).unwrap());
    for &(key, size) in frames {
        split::write_frame(
            &mut bytes,
            &mut credits,
            key,
            size,
            &vec![key.tag.surface.view.generation.get() as u8; size.rgba_bytes()],
        )
        .unwrap();
    }
    bytes
}

fn reaped() -> Reap {
    Reap::Reaped {
        status: ExitStatus::from_raw(0),
        after_deadline: false,
    }
}

#[derive(Default)]
struct Observer {
    pending: Vec<u8>,
    flush: Option<SyncSender<Vec<u8>>>,
    release: Option<Receiver<()>>,
}

impl Write for Observer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(tx) = &self.flush {
            tx.try_send(std::mem::take(&mut self.pending))
                .map_err(io::Error::other)?;
        }
        if let Some(rx) = &self.release {
            rx.recv_timeout(WAIT).map_err(io::Error::other)?;
        }
        Ok(())
    }
}

fn observed_writer(release: Option<Receiver<()>>) -> (Observer, Receiver<Vec<u8>>) {
    let (tx, rx) = mpsc::sync_channel(LANE_CAPACITY);
    (
        Observer {
            flush: Some(tx),
            release,
            ..Observer::default()
        },
        rx,
    )
}

fn commands(bytes: &[u8], id: SessionId) -> Vec<Command> {
    let mut input = bytes;
    let mut commands = Vec::new();
    while let Some(packet) = split::read_command(&mut input, id).unwrap() {
        commands.push(packet.body);
    }
    commands
}

#[test]
fn successive_sessions_ack_exact_a_and_b_only_after_handoff_and_flush() {
    for id in [session(11), session(12)] {
        let a = key(id, Slot::A);
        let b = key(id, Slot::B);
        let (permit, gate) = mpsc::sync_channel(1);
        let (sink, flushes) = observed_writer(Some(gate));
        let link = SplitSession::with_pipes(
            id,
            Cursor::new(wire(id, &[(a, extent()), (b, extent())])),
            sink,
            reaped,
        );
        assert_eq!(flushes.recv_timeout(WAIT).unwrap(), hello(id));
        permit.send(()).unwrap();
        assert!(matches!(
            link.notices.recv_blocking().unwrap(),
            Notice::Hello
        ));

        for expected in [a, b] {
            let Notice::Pixels(lease) = link.notices.recv_blocking().unwrap() else {
                panic!("expected an exact fixed-size frame")
            };
            assert_eq!(flushes.try_recv(), Err(TryRecvError::Empty));
            assert!(link.notices.is_empty());
            lease
                .transfer(|frame| {
                    assert_eq!(frame.key(), expected);
                    assert_eq!(frame.extent(), extent());
                    assert_eq!(frame.rgba().len(), extent().rgba_bytes());
                    assert_eq!(
                        frame.rgba()[0],
                        expected.tag.surface.view.generation.get() as u8
                    );
                    // Even inside the consumer there has been no wire ACK.
                    assert_eq!(flushes.try_recv(), Err(TryRecvError::Empty));
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                commands(&flushes.recv_timeout(WAIT).unwrap(), id),
                [Command::FrameAck(expected.tag)]
            );
            // Writer has the ACK but the ACK flush still has not returned.
            assert!(link.notices.is_empty());
            assert!(!link.joined.is_finished());
            permit.send(()).unwrap();
        }

        let stopped = link.joined.join().unwrap();
        assert!(
            matches!(&stopped.reap, Reap::Reaped { status, after_deadline: false } if status.success())
        );
        stopped.into_result().unwrap();
        assert!(link.notices.recv_blocking().is_err());
        assert_eq!(flushes.try_recv(), Err(TryRecvError::Disconnected));
    }
}

#[test]
fn wrong_session_ae01_and_short_hello_never_publish_ae02_hello() {
    let id = session(21);
    for (bytes, kind) in [
        (hello(session(20)), io::ErrorKind::InvalidData),
        (b"AE01\n".to_vec(), io::ErrorKind::InvalidData),
        (hello(id)[..6].to_vec(), io::ErrorKind::UnexpectedEof),
        (Vec::new(), io::ErrorKind::UnexpectedEof),
    ] {
        let link = SplitSession::with_pipes(id, Cursor::new(bytes), io::sink(), reaped);
        let stopped = link.joined.join().unwrap();
        assert!(
            matches!(&stopped.reap, Reap::Reaped { status, after_deadline: false } if status.success())
        );
        assert_eq!(stopped.into_result().unwrap_err().kind(), kind);
        assert!(link.notices.recv_blocking().is_err());
    }
}

#[test]
fn wrong_binding_size_generation_or_extent_never_transfers_or_acks() {
    let id = session(31);
    for (bad_surface, size) in [
        (
            Surface {
                view: View {
                    slot: Slot::A,
                    generation: BindingGeneration::new(9).unwrap(),
                },
                ..surface(Slot::A)
            },
            extent(),
        ),
        (
            Surface {
                size: SizeGeneration::new(2).unwrap(),
                ..surface(Slot::A)
            },
            extent(),
        ),
        (surface(Slot::A), Extent::new(180, 320).unwrap()),
    ] {
        let mut frame = key(id, Slot::A);
        frame.tag.surface = bad_surface;
        let (sink, flushes) = observed_writer(None);
        let link =
            SplitSession::with_pipes(id, Cursor::new(wire(id, &[(frame, size)])), sink, reaped);
        assert_eq!(
            link.joined
                .join()
                .unwrap()
                .into_result()
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert!(matches!(
            link.notices.recv_blocking().unwrap(),
            Notice::Hello
        ));
        assert!(link.notices.recv_blocking().is_err());
        assert_eq!(flushes.into_iter().collect::<Vec<_>>(), [hello(id)]);
    }
}

#[test]
fn previous_session_records_never_cross_a_matching_hello() {
    let current = session(32);
    let previous = session(31);
    let mut event = Vec::new();
    split::write_event(
        &mut event,
        &Message {
            session: previous,
            body: Event::Applied(RequestId::new(1).unwrap()),
        },
    )
    .unwrap();
    let frame = wire(previous, &[(key(previous, Slot::B), extent())]);
    for record in [&event[..], &frame[hello(previous).len()..]] {
        let mut bytes = hello(current);
        bytes.extend_from_slice(record);
        let (sink, flushes) = observed_writer(None);
        let link = SplitSession::with_pipes(current, Cursor::new(bytes), sink, reaped);
        let error = link.joined.join().unwrap().into_result().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "wrong AE02 session");
        assert!(matches!(
            link.notices.recv_blocking().unwrap(),
            Notice::Hello
        ));
        assert!(link.notices.recv_blocking().is_err());
        assert_eq!(flushes.into_iter().collect::<Vec<_>>(), [hello(current)]);
    }
}

#[test]
fn an_already_acked_sequence_is_not_delivered_twice() {
    let id = session(41);
    let old = key(id, Slot::A);
    let first = wire(id, &[(old, extent())]);
    // The second packet is a delayed duplicate on this same scripted pipe.
    let mut bytes = first.clone();
    bytes.extend_from_slice(&first[hello(id).len()..]);
    let (sink, flushes) = observed_writer(None);
    let link = SplitSession::with_pipes(id, Cursor::new(bytes), sink, reaped);
    assert!(matches!(
        link.notices.recv_blocking().unwrap(),
        Notice::Hello
    ));
    let Notice::Pixels(lease) = link.notices.recv_blocking().unwrap() else {
        panic!("missing first frame")
    };
    lease
        .transfer(|frame| {
            assert_eq!(frame.key(), old);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        link.joined
            .join()
            .unwrap()
            .into_result()
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert!(link.notices.recv_blocking().is_err());
    let records = flushes.into_iter().collect::<Vec<_>>();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0], hello(id));
    assert_eq!(commands(&records[1], id), [Command::FrameAck(old.tag)]);
}

#[test]
fn abandoning_or_rejecting_a_lease_does_not_ack() {
    let id = session(51);
    for reject_in_consumer in [false, true] {
        let (sink, flushes) = observed_writer(None);
        let link = SplitSession::with_pipes(
            id,
            Cursor::new(wire(id, &[(key(id, Slot::A), extent())])),
            sink,
            reaped,
        );
        assert!(matches!(
            link.notices.recv_blocking().unwrap(),
            Notice::Hello
        ));
        let Notice::Pixels(lease) = link.notices.recv_blocking().unwrap() else {
            panic!("missing lease")
        };
        if reject_in_consumer {
            assert_eq!(
                lease
                    .transfer(|_| Err(io::Error::other("not installed")))
                    .unwrap_err()
                    .to_string(),
                "not installed"
            );
        } else {
            drop(lease);
        }
        assert_eq!(
            link.joined
                .join()
                .unwrap()
                .into_result()
                .unwrap_err()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(flushes.into_iter().collect::<Vec<_>>(), [hello(id)]);
    }
}

#[test]
fn eof_is_not_a_reap_receipt() {
    let id = session(61);
    let (waiting, arrived) = mpsc::sync_channel(1);
    let (finish, release) = mpsc::sync_channel(1);
    let link = SplitSession::with_pipes(id, Cursor::new(hello(id)), io::sink(), move || {
        waiting.send(()).unwrap();
        release.recv_timeout(WAIT).unwrap();
        Reap::NotReaped(io::ErrorKind::PermissionDenied.into())
    });
    arrived.recv_timeout(WAIT).unwrap();
    assert!(link.client.is_stopping());
    assert!(!link.joined.is_finished());
    finish.send(()).unwrap();
    let stopped = link.joined.join().unwrap();
    assert!(matches!(&stopped.reap, Reap::NotReaped(_)));
    assert_eq!(
        stopped.into_result().unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn an_observed_exit_after_the_deadline_keeps_the_timeout_failure() {
    let id = session(62);
    let link = SplitSession::with_pipes(id, Cursor::new(hello(id)), io::sink(), || Reap::Reaped {
        status: ExitStatus::from_raw(0),
        after_deadline: true,
    });
    let stopped = link.joined.join().unwrap();
    assert!(
        matches!(&stopped.reap, Reap::Reaped { status, after_deadline: true } if status.success())
    );
    assert_eq!(
        stopped.into_result().unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
}

struct HoldEof {
    prefix: Cursor<Vec<u8>>,
    release: Option<Receiver<()>>,
}

impl Read for HoldEof {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let count = self.prefix.read(out)?;
        if count == 0
            && let Some(release) = self.release.take()
        {
            release.recv_timeout(WAIT).map_err(io::Error::other)?;
        }
        Ok(count)
    }
}

fn hold_eof(id: SessionId) -> (SyncSender<()>, HoldEof) {
    let (tx, rx) = mpsc::sync_channel(1);
    (
        tx,
        HoldEof {
            prefix: Cursor::new(hello(id)),
            release: Some(rx),
        },
    )
}

fn open(request: u64) -> Command {
    Command::Change(
        RequestId::new(request).unwrap(),
        Change::Open(surface(Slot::A).view),
    )
}

#[test]
fn fixed_transport_refuses_resize_close_and_manual_ack_and_keeps_click_adjacent() {
    let id = session(71);
    let (eof, script) = hold_eof(id);
    let (sink, flushes) = observed_writer(None);
    let link = SplitSession::with_pipes(id, script, sink, reaped);
    assert!(matches!(
        link.notices.recv_blocking().unwrap(),
        Notice::Hello
    ));
    assert_eq!(flushes.recv_timeout(WAIT).unwrap(), hello(id));
    let a = surface(Slot::A);
    let request = RequestId::new(2).unwrap();
    for change in [
        Change::Resize(a, Viewport::new(extent(), 1.).unwrap()),
        Change::Close(a.view),
    ] {
        assert_eq!(
            link.client
                .send(Command::Change(request, change))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }
    assert!(
        link.client
            .send(Command::FrameAck(key(id, Slot::A).tag))
            .is_err()
    );

    let inputs = (*b"MDU").map(|tag| RoutedInput {
        surface: a,
        focus: FocusGeneration::new(3).unwrap(),
        input: WebInput::new(Control::Pointer(tag, 12., 22., 0.)).unwrap(),
    });
    link.client.send(open(1)).unwrap();
    link.client.click(inputs.clone()).unwrap();
    link.client.send(open(3)).unwrap();
    assert_eq!(
        commands(&flushes.recv_timeout(WAIT).unwrap(), id),
        [open(1)]
    );
    assert_eq!(
        commands(&flushes.recv_timeout(WAIT).unwrap(), id),
        inputs.map(Command::Input)
    );
    assert_eq!(
        commands(&flushes.recv_timeout(WAIT).unwrap(), id),
        [open(3)]
    );
    link.client.stop();
    eof.send(()).unwrap();
    link.joined.join().unwrap().into_result().unwrap();
}

#[test]
fn saturated_command_and_notice_lanes_fail_without_growing() {
    let id = session(81);
    let (eof, script) = hold_eof(id);
    let (permit, gate) = mpsc::sync_channel(1);
    let (sink, flushes) = observed_writer(Some(gate));
    let link = SplitSession::with_pipes(id, script, sink, reaped);
    assert_eq!(flushes.recv_timeout(WAIT).unwrap(), hello(id));
    assert!(matches!(
        link.notices.recv_blocking().unwrap(),
        Notice::Hello
    ));
    for n in 1..=LANE_CAPACITY {
        link.client.send(open(n as u64)).unwrap();
    }
    assert_eq!(
        link.client
            .send(open(LANE_CAPACITY as u64 + 1))
            .unwrap_err()
            .kind(),
        io::ErrorKind::WouldBlock
    );
    link.client.stop();
    eof.send(()).unwrap();
    permit.send(()).unwrap();
    link.joined.join().unwrap().into_result().unwrap();
    assert_eq!(flushes.try_recv(), Err(TryRecvError::Disconnected));

    let mut data = hello(id);
    for n in 1..=LANE_CAPACITY {
        split::write_event(
            &mut data,
            &Message {
                session: id,
                body: Event::Applied(RequestId::new(n as u64).unwrap()),
            },
        )
        .unwrap();
    }
    let link = SplitSession::with_pipes(id, Cursor::new(data), io::sink(), reaped);
    assert_eq!(
        link.joined
            .join()
            .unwrap()
            .into_result()
            .unwrap_err()
            .kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(link.notices.len(), LANE_CAPACITY); // Includes the hello.
    assert!(matches!(
        link.notices.recv_blocking().unwrap(),
        Notice::Hello
    ));
    for n in 1..LANE_CAPACITY {
        let Notice::Event(event) = link.notices.recv_blocking().unwrap() else {
            panic!("expected the original FIFO event")
        };
        assert_eq!(event.session, id);
        assert_eq!(
            event.body,
            Event::Applied(RequestId::new(n as u64).unwrap())
        );
    }
    assert!(link.notices.recv_blocking().is_err());
}
