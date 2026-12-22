use super::{
    BindingGeneration, Change, Command, Event, HostPacket, PageField, Pipe, RequestId,
    SizeGeneration, Slot, Surface, is_start, run_host, surface,
};
use render_bridge::split::{BuiltinPage, HistoryAvailability, HistoryDirection};

fn next_event(pipe: &mut Pipe) -> Event {
    loop {
        match pipe.next() {
            HostPacket::Frame(frame) => pipe.ack(frame),
            HostPacket::Event(event) => return event.body,
        }
    }
}

fn no_unsolicited_report(event: &Event) {
    assert!(
        !matches!(
            event,
            Event::Page(page) if matches!(page.field, PageField::History(_) | PageField::Traversal(..))
        ),
        "a client without an active query got a history report"
    );
}

fn wait_route(
    pipe: &mut Pipe,
    request: RequestId,
    target: Surface,
    is_expected: impl Fn(&str) -> bool,
) -> String {
    let (mut applied, mut url) = (false, None);
    while !applied || url.is_none() {
        let event = next_event(pipe);
        no_unsolicited_report(&event);
        match event {
            Event::Applied(id) if id == request => applied = true,
            Event::Rejected(id) if id == request => panic!("local route request rejected"),
            Event::Page(page)
                if page.view == target.view
                    && page.field == PageField::Url
                    && is_expected(page.text()) =>
            {
                url = Some(page.text().to_owned());
            }
            _ => {}
        }
    }
    url.unwrap()
}

fn wait_receipt(pipe: &mut Pipe, request: RequestId, accepted: bool) {
    loop {
        let event = next_event(pipe);
        no_unsolicited_report(&event);
        match event {
            Event::Applied(id) if id == request => {
                assert!(accepted, "stale or hidden surface accepted");
                return;
            }
            Event::Rejected(id) if id == request => {
                assert!(!accepted, "current surface rejected");
                return;
            }
            _ => {}
        }
    }
}

fn snapshot(pipe: &mut Pipe, request: RequestId, target: Surface, back: bool, forward: bool) {
    pipe.send(Command::QueryHistory(request, target));
    loop {
        match next_event(pipe) {
            Event::Page(page) => {
                if let PageField::History(report) = page.field {
                    assert_eq!(page.view, target.view);
                    assert_eq!(report.request, request);
                    assert_eq!(report.size, target.size);
                    assert!(page.text().is_empty());
                    assert_eq!(
                        report.availability,
                        HistoryAvailability::Known { back, forward }
                    );
                    return;
                }
            }
            Event::Rejected(id) if id == request => panic!("valid history query rejected"),
            Event::Applied(id) if id == request => {
                panic!("query returned a receipt instead of history")
            }
            _ => {}
        }
    }
}

#[test]
fn actual_ae02_traversal_receipt_is_terminal_for_its_selected_binding() {
    use render_bridge::split::TraversalState;
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let id = |n| RequestId::new(n).unwrap();
        pipe.send(Command::Change(id(1), Change::Open(a.view)));
        let start = wait_route(&mut pipe, id(1), a, is_start);
        let about = format!("{start}about");
        pipe.send(Command::Navigate(id(2), a.view, BuiltinPage::About));
        wait_route(&mut pipe, id(2), a, |url| url == about);
        snapshot(&mut pipe, id(3), a, true, false);
        for (request, direction, url) in [
            (id(4), HistoryDirection::Back, &start),
            (id(5), HistoryDirection::Forward, &about),
        ] {
            pipe.send(Command::TraverseAndReport(request, a.view, direction));
            let (mut moved, mut processed) = (false, false);
            while !(moved && processed) {
                match next_event(&mut pipe) {
                    Event::Page(p) => match p.field {
                        PageField::Traversal(r, outcome) => {
                            assert!(!processed);
                            assert_eq!(
                                (p.view, r, outcome),
                                (a.view, request, TraversalState::Processed)
                            );
                            assert!(p.text().is_empty());
                            processed = true;
                        }
                        PageField::Url if p.view == a.view && p.text() == url => moved = true,
                        _ => {}
                    },
                    Event::Rejected(r) | Event::Applied(r) if r == request => {
                        panic!("expected a terminal traversal receipt")
                    }
                    _ => {}
                }
            }
        }
        // Unavailable direction and stale view are rejected before dispatch.
        pipe.send(Command::TraverseAndReport(
            id(6),
            a.view,
            HistoryDirection::Forward,
        ));
        wait_receipt(&mut pipe, id(6), false);
        let mut stale = a.view;
        stale.generation = BindingGeneration::new(77).unwrap();
        pipe.send(Command::TraverseAndReport(
            id(7),
            stale,
            HistoryDirection::Back,
        ));
        wait_receipt(&mut pipe, id(7), false);
        snapshot(&mut pipe, id(8), a, true, false);
        // Input and Servo run asynchronously: if the callback already won it
        // is Processed; otherwise close must retire this wait. Exactly one
        // terminal must precede the close ACK, and none may follow a rebind.
        pipe.send(Command::TraverseAndReport(
            id(9),
            a.view,
            HistoryDirection::Back,
        ));
        pipe.send(Command::Change(id(10), Change::Close(a.view)));
        let mut terminal = false;
        loop {
            match next_event(&mut pipe) {
                Event::Page(p) if matches!(p.field, PageField::Traversal(..)) => {
                    assert!(!terminal && p.view == a.view);
                    assert!(
                        matches!(p.field, PageField::Traversal(r,TraversalState::Retired|TraversalState::Processed) if r==id(9))
                    );
                    terminal = true;
                }
                Event::Applied(r) if r == id(10) => {
                    assert!(terminal);
                    break;
                }
                Event::Rejected(r) if r == id(9) || r == id(10) => {
                    panic!("live history or close unexpectedly refused")
                }
                _ => {}
            }
        }
        let mut reopened = a;
        reopened.view.generation = BindingGeneration::new(2).unwrap();
        pipe.send(Command::Change(id(11), Change::Open(reopened.view)));
        wait_route(&mut pipe, id(11), reopened, is_start);
        pipe.send(Command::TraverseAndReport(
            id(12),
            a.view,
            HistoryDirection::Back,
        ));
        wait_receipt(&mut pipe, id(12), false);
        snapshot(&mut pipe, id(13), reopened, false, false);
        pipe.close();
    });
}

#[test]
fn actual_ae02_history_snapshot_is_pull_only_and_follows_the_exact_visible_view() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let stale_b = surface(Slot::B);
        let mut b = stale_b;
        b.view.generation = BindingGeneration::new(2).unwrap();
        let other_size_b = Surface {
            size: SizeGeneration::new(2).unwrap(),
            ..b
        };
        let id = |n| RequestId::new(n).unwrap();

        // An old caller opens/selects without requesting or receiving history metadata.
        pipe.send(Command::Change(id(1), Change::Open(a.view)));
        let start = wait_route(&mut pipe, id(1), a, is_start);
        pipe.send(Command::Change(id(2), Change::Select(a.view)));
        wait_receipt(&mut pipe, id(2), true);
        snapshot(&mut pipe, id(3), a, false, false);

        let about = format!("{start}about");
        pipe.send(Command::Navigate(id(4), a.view, BuiltinPage::About));
        wait_route(&mut pipe, id(4), a, |url| url == about);
        snapshot(&mut pipe, id(5), a, true, false);

        pipe.send(Command::Navigate(id(6), a.view, BuiltinPage::Start));
        wait_route(&mut pipe, id(6), a, |url| url == start);
        // The same Start URL as on open now has Back, without guessing from URL.
        snapshot(&mut pipe, id(7), a, true, false);

        pipe.send(Command::History(id(8), a.view, HistoryDirection::Back));
        wait_route(&mut pipe, id(8), a, |url| url == about);
        snapshot(&mut pipe, id(9), a, true, true);

        pipe.send(Command::History(id(10), a.view, HistoryDirection::Back));
        wait_route(&mut pipe, id(10), a, |url| url == start);
        snapshot(&mut pipe, id(11), a, false, true);

        pipe.send(Command::History(id(12), a.view, HistoryDirection::Forward));
        wait_route(&mut pipe, id(12), a, |url| url == about);
        snapshot(&mut pipe, id(13), a, true, true);

        pipe.send(Command::Change(id(14), Change::Open(b.view)));
        pipe.send(Command::Change(id(15), Change::Select(b.view)));
        wait_route(&mut pipe, id(15), b, |url| url == start);
        snapshot(&mut pipe, id(16), b, false, false);
        for (request, target) in [
            (id(16), b),
            (id(17), a),
            (id(18), stale_b),
            (id(19), other_size_b),
        ] {
            pipe.send(Command::QueryHistory(request, target));
            wait_receipt(&mut pipe, request, false);
        }
        snapshot(&mut pipe, id(20), b, false, false);

        pipe.send(Command::Change(id(21), Change::Select(a.view)));
        wait_receipt(&mut pipe, id(21), true);
        snapshot(&mut pipe, id(22), a, true, true);
        pipe.close();
    });
}
