//! Actual owned two-view transport. Hold B's old frame until A handles input.
use super::*;
use render_bridge::split::PageEvent;

fn peer_kept_start(page: &PageEvent, peer: View, initial: &str) {
    if page.view != peer {
        return;
    }
    match page.field {
        PageField::Url => assert_eq!(page.text(), initial),
        PageField::Title => assert_eq!(page.text(), "Aether"),
        _ => {}
    }
}

#[test]
fn actual_split_peer_resize_keeps_already_confirmed_active_input() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let b = surface(Slot::B);
        let request = |n| RequestId::new(n).unwrap();
        pipe.send(Command::Change(request(1), Change::Open(a.view)));
        let initial = loop {
            match pipe.next() {
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body
                        && page.view == a.view
                        && page.field == PageField::Url
                        && is_start(page.text())
                    {
                        break page.text().to_owned();
                    }
                }
                HostPacket::Frame(frame) => pipe.ack(frame),
            }
        };
        pipe.send(Command::Change(request(2), Change::Open(b.view)));
        pipe.send(Command::Change(request(3), Change::SetSplit(true)));

        let mut old = [None, None];
        let (mut split, mut peer_url, mut peer_title) = (false, false, false);
        while !split || !peer_url || !peer_title || old.iter().any(Option::is_none) {
            match pipe.next() {
                HostPacket::Event(event) => {
                    split |= event.body == Event::Applied(request(3));
                    if let Event::Page(page) = event.body
                        && page.view == b.view
                    {
                        peer_url |= page.field == PageField::Url && page.text() == initial;
                        peer_title |= page.field == PageField::Title && page.text() == "Aether";
                    }
                }
                HostPacket::Frame(frame) => {
                    let route = frame.key().tag.surface;
                    let i = usize::from(route.view.slot == Slot::B);
                    assert_eq!(route, [a, b][i]);
                    assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                    if painted(&frame) {
                        assert!(old[i].replace(frame).is_none());
                    } else {
                        pipe.ack(frame);
                    }
                }
            }
        }

        let generation = FocusGeneration::new(1).unwrap();
        let confirmed = Focus {
            generation,
            target: Some(a.view),
        };
        pipe.send(Command::SetFocus(confirmed));
        pipe.expect_event_with_credits_held(Event::FocusConfirmed(confirmed));

        let mut old_a = old[0].take().unwrap();
        if link(&old_a).is_none() {
            pipe.ack(old_a);
            pointer(&mut pipe, a, generation, b'W', 75., 125., -420.);
            old_a = loop {
                match pipe.next() {
                    HostPacket::Frame(frame) => {
                        assert_eq!(frame.key().tag.surface, a);
                        if link(&frame).is_some() {
                            break frame;
                        }
                        pipe.ack(frame);
                    }
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body {
                            peer_kept_start(&page, b.view, &initial);
                        }
                    }
                }
            };
        }
        let (x, y) = link(&old_a).expect("unique local link");
        let old_b = old[1].take().unwrap();
        let viewport = Viewport::new(Extent::new(640, 90).unwrap(), 1.).unwrap();
        pipe.send(Command::Change(request(4), Change::Resize(b, viewport)));
        loop {
            match pipe.next() {
                HostPacket::Event(event) if event.body == Event::Applied(request(4)) => break,
                HostPacket::Event(event) if event.body == Event::Rejected(request(4)) => {
                    panic!("visible peer resize was rejected")
                }
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body {
                        peer_kept_start(&page, b.view, &initial);
                    }
                }
                HostPacket::Frame(_) => panic!("a slot sent another frame before its ACK"),
            }
        }

        // Intentionally keep B's old credit here. No new focus confirmation
        // is sent: the already-confirmed A must still receive ordinary input.
        for button in [b'M', b'D', b'U'] {
            pointer(&mut pipe, a, generation, button, x, y, 0.);
        }
        let old_a_sequence = old_a.key().tag.sequence;
        pipe.ack(old_a);
        let about = format!("{initial}about");
        let (mut arrived, mut titled, mut about_frame) = (false, false, None);
        while !arrived || !titled || about_frame.is_none() {
            match pipe.next() {
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body {
                        peer_kept_start(&page, b.view, &initial);
                        if page.view == a.view {
                            arrived |= page.field == PageField::Url && page.text() == about;
                            titled |= page.field == PageField::Title
                                && page.text() == "О проекте — Aether";
                        }
                    }
                }
                HostPacket::Frame(frame) => {
                    assert_eq!(frame.key().tag.surface, a, "B still awaits ACK");
                    assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                    assert!(frame.key().tag.sequence > old_a_sequence);
                    if painted(&frame) && about_badge(&frame) {
                        about_frame = Some(frame);
                    } else {
                        pipe.ack(frame);
                    }
                }
            }
        }

        let old_b_sequence = old_b.key().tag.sequence;
        pipe.ack(old_b);
        let resized = loop {
            match pipe.next() {
                HostPacket::Frame(frame) => break frame,
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body {
                        peer_kept_start(&page, b.view, &initial);
                    }
                }
            }
        };
        assert_eq!(resized.key().tag.surface.view, b.view);
        assert_eq!(
            resized.key().tag.surface.size,
            SizeGeneration::new(2).unwrap()
        );
        assert!(resized.key().tag.sequence > old_b_sequence);
        assert_eq!(resized.extent(), viewport.extent());
        assert!(
            reflowed_card(&resized),
            "B's first resized frame must show the new CSS edge"
        );
        pipe.ack(resized);
        pipe.ack(about_frame.unwrap());
        pipe.close();
    });
}
