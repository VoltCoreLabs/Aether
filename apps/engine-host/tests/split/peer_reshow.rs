//! First visible CPU frame of an already published AE02 peer.
use super::*;

#[test]
fn actual_split_peer_reshow_waits_for_the_first_current_frame() {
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
        pipe.until_event(Event::Applied(request(2)));
        pipe.send(Command::Change(request(3), Change::SetSplit(true)));
        let (mut frames, mut split) = ([None, None], false);
        while !split || frames.iter().any(Option::is_none) {
            match pipe.next() {
                HostPacket::Event(event) => split |= event.body == Event::Applied(request(3)),
                HostPacket::Frame(frame) => {
                    let route = frame.key().tag.surface;
                    let i = usize::from(route.view.slot == Slot::B);
                    assert_eq!(route, [a, b][i]);
                    assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                    if painted(&frame) {
                        assert!(frames[i].replace(frame).is_none());
                    } else {
                        pipe.ack(frame);
                    }
                }
            }
        }

        let viewport = Viewport::new(Extent::new(640, 90).unwrap(), 1.).unwrap();
        pipe.send(Command::Change(request(4), Change::Resize(a, viewport)));
        pipe.expect_event_with_credits_held(Event::Applied(request(4)));
        pipe.ack(frames[0].take().unwrap());
        let published_a = next_frame(&mut pipe);
        let a_key = published_a.key();
        assert_eq!(a_key.tag.surface.view, a.view);
        assert_eq!(a_key.tag.surface.size, SizeGeneration::new(2).unwrap());
        assert_eq!(published_a.extent(), viewport.extent());
        assert!(reflowed_card(&published_a));

        let focus = Focus {
            generation: FocusGeneration::new(1).unwrap(),
            target: Some(b.view),
        };
        pipe.send(Command::SetFocus(focus));
        pipe.expect_event_with_credits_held(Event::FocusConfirmed(focus));
        let mut old_b = frames[1].take().unwrap();
        if link(&old_b).is_none() {
            pipe.ack(old_b);
            pointer(&mut pipe, b, focus.generation, b'W', 75., 125., -420.);
            old_b = loop {
                let frame = next_frame(&mut pipe);
                assert_eq!(frame.key().tag.surface, b);
                if link(&frame).is_some() {
                    break frame;
                }
                pipe.ack(frame);
            };
        }
        let (x, y) = link(&old_b).expect("visible built-in link on B");

        pipe.send(Command::Change(request(5), Change::SetSplit(false)));
        pipe.expect_event_with_credits_held(Event::Applied(request(5)));
        pipe.send(Command::Change(request(6), Change::SetSplit(true)));
        pipe.expect_event_with_credits_held(Event::Applied(request(6)));

        // No focus renewal after re-show, and deliberately keep A's old ACK.
        for button in [b'M', b'D', b'U'] {
            pointer(&mut pipe, b, focus.generation, button, x, y, 0.);
        }
        pipe.ack(old_b);
        let about = format!("{initial}about");
        let (mut arrived, mut titled, mut about_frame) = (false, false, None);
        while !arrived || !titled || about_frame.is_none() {
            match pipe.next() {
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body {
                        if page.view == a.view && page.field == PageField::Url {
                            assert_eq!(page.text(), initial);
                        }
                        if page.view == b.view {
                            arrived |= page.field == PageField::Url && page.text() == about;
                            titled |= page.field == PageField::Title
                                && page.text() == "О проекте — Aether";
                        }
                    }
                }
                HostPacket::Frame(frame) => {
                    assert_eq!(frame.key().tag.surface, b, "A still awaits ACK");
                    assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                    if painted(&frame) && about_badge(&frame) {
                        about_frame = Some(frame);
                    } else {
                        pipe.ack(frame);
                    }
                }
            }
        }

        pipe.ack(published_a);
        let first = next_frame(&mut pipe);
        assert_eq!(first.key().tag.surface, a_key.tag.surface);
        assert!(first.key().tag.sequence > a_key.tag.sequence);
        assert_eq!(first.extent(), viewport.extent());
        assert!(
            reflowed_card(&first),
            "first wire frame after re-show lacks A's CSS edge"
        );
        pipe.ack(first);
        pipe.ack(about_frame.unwrap());
        pipe.close();
    });
}

#[test]
fn actual_ae02_reselection_returns_current_pixels_in_the_first_frame() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let b = surface(Slot::B);
        let request = |n| RequestId::new(n).unwrap();
        let [initial_a, initial_b] = open_visible_pair(&mut pipe, painted, false);
        let b_frame = initial_b.unwrap();

        let extent = Extent::new(640, 90).unwrap();
        let viewport = Viewport::new(extent, 1.).unwrap();
        pipe.send(Command::Change(request(4), Change::Resize(a, viewport)));
        pipe.expect_event_with_credits_held(Event::Applied(request(4)));
        pipe.ack(initial_a.unwrap());
        let before = next_frame(&mut pipe);
        let before_key = before.key();
        assert_eq!(before_key.tag.surface.view, a.view);
        assert_eq!(before_key.tag.surface.size, SizeGeneration::new(2).unwrap());
        assert_eq!(before.extent(), extent);
        assert!(reflowed_card(&before), "the initial resize must reflow A");

        // Leave both old leases held through the switch, hide and reselect.
        // A returns as the only visible slot, not via SetSplit(true).
        for (number, change) in [
            (5, Change::Select(b.view)),
            (6, Change::SetSplit(false)),
            (7, Change::Select(a.view)),
        ] {
            pipe.send(Command::Change(request(number), change));
            pipe.expect_event_with_credits_held(Event::Applied(request(number)));
        }

        pipe.ack(before);
        let first = next_frame(&mut pipe);
        let first_key = first.key();
        assert_eq!(first_key.tag.surface, before_key.tag.surface);
        assert!(first_key.tag.sequence > before_key.tag.sequence);
        assert_eq!(first.extent(), extent);
        assert!(
            reflowed_card(&first),
            "first wire frame after selecting A lacks its CSS edge: sequence={}->{} class={}",
            before_key.tag.sequence.get(),
            first_key.tag.sequence.get(),
            failed_peer_pixel_class(first.rgba(), extent),
        );
        pipe.ack(first);
        pipe.ack(b_frame);
        pipe.close();
    });
}

#[test]
fn actual_ae02_closing_the_selected_view_reveals_its_peers_current_first_frame() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let b = surface(Slot::B);
        let request = |n| RequestId::new(n).unwrap();
        let [initial_a, initial_b] = open_visible_pair(&mut pipe, painted, false);
        let b_frame = initial_b.unwrap();

        let extent = Extent::new(640, 90).unwrap();
        let viewport = Viewport::new(extent, 1.).unwrap();
        pipe.send(Command::Change(request(4), Change::Resize(a, viewport)));
        pipe.expect_event_with_credits_held(Event::Applied(request(4)));
        pipe.ack(initial_a.unwrap());
        let published_a = next_frame(&mut pipe);
        let published_key = published_a.key();
        assert_eq!(published_key.tag.surface.view, a.view);
        assert_eq!(
            published_key.tag.surface.size,
            SizeGeneration::new(2).unwrap()
        );
        assert_eq!(published_a.extent(), extent);
        assert!(
            reflowed_card(&published_a),
            "the initial resize must reflow A"
        );

        // Closing the selected B, not Select(A) or SetSplit(true), reveals A.
        // Leave both old leases held until the close has been applied.
        for (number, change) in [
            (5, Change::Select(b.view)),
            (6, Change::SetSplit(false)),
            (7, Change::Close(b.view)),
        ] {
            pipe.send(Command::Change(request(number), change));
            pipe.expect_event_with_credits_held(Event::Applied(request(number)));
        }

        pipe.ack(published_a);
        let first = next_frame(&mut pipe);
        let first_key = first.key();
        assert_eq!(first_key.tag.surface, published_key.tag.surface);
        assert!(first_key.tag.sequence > published_key.tag.sequence);
        assert_eq!(first.extent(), extent);
        assert!(
            reflowed_card(&first),
            "first wire frame after closing selected B lacks A's CSS edge: sequence={}->{} class={}",
            published_key.tag.sequence.get(),
            first_key.tag.sequence.get(),
            failed_peer_pixel_class(first.rgba(), extent),
        );
        pipe.ack(first);
        pipe.ack(b_frame);
        pipe.close();
    });
}
