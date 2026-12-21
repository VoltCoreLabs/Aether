use super::*;
use render_bridge::split::BuiltinPage;

fn request(n: u64) -> RequestId {
    RequestId::new(n).unwrap()
}

fn ordinary_receipt_with_credit_held(pipe: &mut Pipe, expected: Event) {
    loop {
        match pipe.next() {
            HostPacket::Event(event) if event.body == expected => return,
            HostPacket::Event(event) => assert!(
                !matches!(event.body, Event::Page(page) if matches!(page.field, PageField::ActivationFrame(_))),
                "activation receipt without the frame's available credit"
            ),
            HostPacket::Frame(_) => panic!("a frame was sent without available credit"),
        }
    }
}

fn first_proven_about(
    pipe: &mut Pipe,
    expected: Surface,
    activation: u64,
    query: u64,
    old: Frame,
) -> Frame {
    let old_tag = old.key().tag;
    pipe.ack(old);
    let prefix = loop {
        match pipe.next() {
            HostPacket::Event(event) => {
                assert_ne!(
                    event.body,
                    Event::Rejected(request(query)),
                    "owned activation rejected"
                );
                if let Event::Page(page) = event.body
                    && let PageField::ActivationFrame(report) = page.field
                {
                    assert_eq!(report.request, request(query));
                    assert_eq!(report.activation, request(activation));
                    assert_eq!(report.frame_tag(page.view).surface, expected);
                    break report.frame_tag(page.view);
                }
            }
            HostPacket::Frame(_) => {
                panic!("a returning frame arrived without its activation prefix")
            }
        }
    };
    let HostPacket::Frame(frame) = pipe.next() else {
        panic!("activation prefix and its frame were split in the writer");
    };
    assert_eq!(frame.key().tag, prefix);
    assert!(prefix.sequence > old_tag.sequence);
    assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
    assert!(painted(&frame) && about_badge(&frame));
    frame
}

#[test]
fn actual_ae02_activation_proves_return_and_close_fallback_after_the_old_ack() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let b = surface(Slot::B);
        let select =
            |id, surface: Surface| Command::Change(request(id), Change::Select(surface.view));
        let observe = |id, activation| Command::RequestActivationFrame {
            request: request(id),
            activation: request(activation),
            target: a,
        };

        pipe.send(Command::Change(request(1), Change::Open(a.view)));
        let mut start = None;
        let mut complete = false;
        while start.is_none() || !complete {
            match pipe.next() {
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body
                        && page.view == a.view
                    {
                        if page.field == PageField::Url && is_start(page.text()) {
                            start = Some(page.text().to_owned());
                        }
                        complete |= page.field == PageField::Load && page.text() == "Complete";
                    }
                }
                HostPacket::Frame(frame) => pipe.ack(frame),
            }
        }
        let start = start.unwrap();
        let about = format!("{start}about");
        pipe.send(Command::Navigate(request(2), a.view, BuiltinPage::About));
        let mut committed = false;
        let old_a = loop {
            match pipe.next() {
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body {
                        committed |= page.view == a.view
                            && page.field == PageField::Url
                            && page.text() == about;
                    }
                }
                HostPacket::Frame(frame) => {
                    assert_eq!(frame.key().tag.surface, a);
                    if committed && painted(&frame) && about_badge(&frame) {
                        break frame;
                    }
                    pipe.ack(frame);
                }
            }
        };
        pipe.send(Command::Change(request(3), Change::Open(b.view)));
        ordinary_receipt_with_credit_held(&mut pipe, Event::Applied(request(3)));
        pipe.send(Command::Change(request(4), Change::SetSplit(true)));
        let (mut applied, mut old_b) = (false, None);
        while !applied || old_b.is_none() {
            match pipe.next() {
                HostPacket::Event(event) => applied |= event.body == Event::Applied(request(4)),
                HostPacket::Frame(frame) => {
                    assert_eq!(frame.key().tag.surface, b);
                    assert!(start_card_layout(&frame));
                    assert!(old_b.replace(frame).is_none());
                }
            }
        }
        let old_b = old_b.unwrap();
        pipe.send(Command::Change(request(5), Change::SetSplit(false)));
        ordinary_receipt_with_credit_held(&mut pipe, Event::Applied(request(5)));

        pipe.send(select(6, b));
        ordinary_receipt_with_credit_held(&mut pipe, Event::Applied(request(6)));
        pipe.send(select(7, a));
        ordinary_receipt_with_credit_held(&mut pipe, Event::Applied(request(7)));
        pipe.send(observe(8, 1)); // Same surface, wrong activation.
        ordinary_receipt_with_credit_held(&mut pipe, Event::Rejected(request(8)));
        pipe.send(observe(9, 7));
        pipe.ack(old_b); // The other slot's credit cannot release A.
        pipe.send(observe(10, 7)); // A still owns its old lease and one pending query.
        ordinary_receipt_with_credit_held(&mut pipe, Event::Rejected(request(10)));
        let returned_a = first_proven_about(&mut pipe, a, 7, 9, old_a);

        pipe.send(select(11, b));
        pipe.until_event(Event::Applied(request(11)));
        pipe.send(Command::Change(request(12), Change::Close(b.view)));
        pipe.until_event(Event::Applied(request(12)));
        pipe.send(observe(13, 7));
        ordinary_receipt_with_credit_held(&mut pipe, Event::Rejected(request(13)));
        pipe.send(Command::RequestActivationFrame {
            request: request(14),
            activation: request(12),
            target: Surface {
                size: SizeGeneration::new(2).unwrap(),
                ..a
            },
        });
        ordinary_receipt_with_credit_held(&mut pipe, Event::Rejected(request(14)));
        pipe.send(observe(15, 12));
        let survivor = first_proven_about(&mut pipe, a, 12, 15, returned_a);
        pipe.ack(survivor);
        pipe.close();
    });
}
