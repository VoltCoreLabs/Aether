use super::*;

fn fixed_start_card(frame: &Frame) -> bool {
    if (frame.extent().width(), frame.extent().height()) != FIXED || !painted(frame) {
        return false;
    }
    let row = &frame.rgba()[120 * 4 * FIXED.0 as usize..];
    // Match the narrow Start page's real card edge, not its extent alone.
    row[12 * 4..13 * 4] == frame.rgba()[..4] && row[24 * 4..25 * 4] == [255; 4]
}

#[test]
fn actual_ae02_resizes_the_only_visible_view_before_and_after_closing_its_peer() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let b = surface(Slot::B);
        let id = |n| RequestId::new(n).unwrap();
        pipe.send(Command::Change(id(1), Change::Open(a.view)));
        pipe.until_event(Event::Applied(id(1)));

        let (mut committed, mut first) = (false, None);
        while !committed || first.is_none() {
            match pipe.next() {
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body
                        && page.view == a.view
                        && page.field == PageField::Url
                    {
                        assert!(is_start(page.text()));
                        committed = true;
                    }
                }
                HostPacket::Frame(frame) => {
                    assert_eq!(frame.key().tag.surface, a);
                    if fixed_start_card(&frame) {
                        assert!(first.replace(frame).is_none());
                    } else {
                        pipe.ack(frame);
                    }
                }
            }
        }

        pipe.send(Command::Change(id(2), Change::Open(b.view)));
        pipe.expect_event_with_credits_held(Event::Applied(id(2)));
        pipe.send(Command::Change(id(3), Change::SetSplit(false)));
        pipe.expect_event_with_credits_held(Event::Applied(id(3)));

        let wide = Viewport::new(Extent::new(640, 90).unwrap(), 1.).unwrap();
        let wide_surface = Surface {
            size: SizeGeneration::new(2).unwrap(),
            ..a
        };
        let over = Viewport::new(Extent::new(640, 91).unwrap(), 1.).unwrap();
        let scaled = Viewport::new(wide.extent(), 1.25).unwrap();
        for (request, surface, viewport) in [
            (id(4), b, wide),
            (id(5), wide_surface, wide),
            (id(6), a, over),
            (id(7), a, scaled),
        ] {
            pipe.send(Command::Change(request, Change::Resize(surface, viewport)));
            pipe.expect_event_with_credits_held(Event::Rejected(request));
        }

        let first = first.unwrap();
        let old = first.key().tag;
        let per_slot = first.extent().rgba_bytes();
        assert_eq!(wide.extent().rgba_bytes(), per_slot);
        pipe.send(Command::Change(id(8), Change::Resize(a, wide)));
        pipe.expect_event_with_credits_held(Event::Applied(id(8)));
        assert_eq!(pipe.credits.in_flight_bytes(), per_slot);
        pipe.ack(first);
        let wide_frame = next_frame(&mut pipe);
        let resized = wide_frame.key().tag;
        assert_eq!(resized.surface, wide_surface);
        assert!(resized.sequence > old.sequence);
        assert_eq!(wide_frame.extent(), wide.extent());
        assert!(reflowed_card(&wide_frame));
        assert_eq!(pipe.credits.in_flight_bytes(), per_slot);

        let fixed = Viewport::new(Extent::new(FIXED.0, FIXED.1).unwrap(), 1.).unwrap();
        pipe.send(Command::Change(id(9), Change::Resize(a, fixed)));
        pipe.expect_event_with_credits_held(Event::Rejected(id(9)));
        // Close only the hidden peer. The selected WebView and its wire
        // lease survive; this time Resize goes through Views::Single.
        pipe.send(Command::Change(id(10), Change::Close(b.view)));
        pipe.expect_event_with_credits_held(Event::Applied(id(10)));
        pipe.send(Command::Change(
            id(11),
            Change::Resize(resized.surface, fixed),
        ));
        pipe.expect_event_with_credits_held(Event::Applied(id(11)));
        assert_eq!(pipe.credits.in_flight_bytes(), per_slot);
        pipe.ack(wide_frame);
        let restored = next_frame(&mut pipe);
        let current = restored.key().tag;
        assert_eq!(current.surface.view, a.view);
        assert_eq!(current.surface.size.get(), resized.surface.size.get() + 1);
        assert!(current.sequence > resized.sequence);
        assert_eq!(restored.extent(), fixed.extent());
        assert!(fixed_start_card(&restored));
        assert_eq!(pipe.credits.in_flight_bytes(), per_slot);
        pipe.ack(restored);
        pipe.close();
    });
}
