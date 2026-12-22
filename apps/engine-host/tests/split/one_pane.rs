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
        let unchanged = Viewport::new(Extent::new(FIXED.0, FIXED.1).unwrap(), 1.).unwrap();
        for (request, surface, viewport) in [
            (id(4), b, wide),
            (id(5), wide_surface, wide),
            (id(6), a, over),
            (id(7), a, unchanged),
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

// At 320 physical pixels the built-in Start card has 16 CSS px of
// padding on both sides, at either CSS viewport. At 1.25x this becomes
// 20 physical px but the card still fits. A scaled/clipped old 288 px
// card is 360 px wide and cannot have both of these straight edges.
fn scaled_card_rows(rgba: &[u8], outside: usize, inside: usize) -> bool {
    const STRIDE: usize = FIXED.0 as usize * 4;
    const WHITE: [u8; 4] = [255; 4];
    if rgba.len() != STRIDE * FIXED.1 as usize {
        return false;
    }
    let canvas = &rgba[..4];
    if !matches!(canvas, [243, 243, 247, 255] | [247, 243, 243, 255]) {
        return false;
    }
    rgba.as_chunks::<STRIDE>().0[108..156].iter().any(|row| {
        let row = row.as_chunks::<4>().0;
        let right = row.len() - 1;
        row[outside] == canvas
            && row[right - outside] == canvas
            && row[inside] == WHITE
            && row[right - inside] == WHITE
    })
}

#[test]
fn dpi_only_css_edges_reject_unscaled_and_stretched_pixels() {
    const W: usize = FIXED.0 as usize;
    let card = |left: usize, right: usize| {
        let mut rgba = [243, 243, 247, 255].repeat(W * FIXED.1 as usize);
        for row in &mut rgba.as_chunks_mut::<{ W * 4 }>().0[108..156] {
            row[left * 4..right * 4].fill(255);
        }
        rgba
    };
    assert!(scaled_card_rows(&card(21, 299), 18, 25));
    assert!(!scaled_card_rows(&card(17, 303), 18, 25));
    assert!(!scaled_card_rows(&card(21, 320), 18, 25));
    assert!(!scaled_card_rows(&card(0, 320), 18, 25));
    assert!(!scaled_card_rows(&[], 18, 25));
}

fn first_at_scale(pipe: &mut Pipe, previous: Frame, target: Surface, enlarged: bool) -> Frame {
    let previous_sequence = previous.key().tag.sequence;
    pipe.ack(previous);
    // The other credit is held (or its binding is closed). Do not skip
    // any image of this slot in pursuit of a later passing CSS frame.
    let first = next_frame(pipe);
    assert_eq!(first.key().tag.surface, target);
    assert!(first.key().tag.sequence > previous_sequence);
    assert_eq!(first.extent().width(), FIXED.0);
    assert_eq!(first.extent().height(), FIXED.1);
    let (outside, inside) = if enlarged { (18, 25) } else { (13, 18) };
    assert!(
        scaled_card_rows(first.rgba(), outside, inside),
        "first exact surface frame does not have both expected CSS edges at this scale"
    );
    first
}

#[test]
fn actual_ae02_dpi_only_resize_stays_on_its_binding_through_select_and_close() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let b = surface(Slot::B);
        let id = |n| RequestId::new(n).unwrap();
        let [Some(first_a), Some(first_b)] = open_visible_pair(
            &mut pipe,
            |frame| scaled_card_rows(frame.rgba(), 13, 18),
            true,
        ) else {
            unreachable!("both original local frames");
        };
        let extent = first_a.extent();
        let normal = Viewport::new(extent, 1.).unwrap();
        let enlarged = Viewport::new(extent, 1.25).unwrap();
        let scaled_a = Surface {
            size: SizeGeneration::new(2).unwrap(),
            ..a
        };

        pipe.send(Command::Change(id(4), Change::SetSplit(false)));
        pipe.expect_event_with_credits_held(Event::Applied(id(4)));
        for (request, target, viewport) in [
            (id(5), b, enlarged),        // hidden peer
            (id(6), scaled_a, enlarged), // not yet the current size generation
            (id(7), a, normal),          // exact viewport no-op
        ] {
            pipe.send(Command::Change(request, Change::Resize(target, viewport)));
            pipe.expect_event_with_credits_held(Event::Rejected(request));
        }
        pipe.send(Command::Change(id(8), Change::Resize(a, enlarged)));
        pipe.expect_event_with_credits_held(Event::Applied(id(8)));
        let resized_a = first_at_scale(&mut pipe, first_a, scaled_a, true);

        pipe.send(Command::Change(id(9), Change::Select(b.view)));
        pipe.expect_event_with_credits_held(Event::Applied(id(9)));
        let returned_b = first_at_scale(&mut pipe, first_b, b, false);
        pipe.send(Command::Change(id(10), Change::Select(a.view)));
        pipe.expect_event_with_credits_held(Event::Applied(id(10)));
        let returned_a = first_at_scale(&mut pipe, resized_a, scaled_a, true);

        pipe.send(Command::Change(id(11), Change::Close(b.view)));
        pipe.expect_event_with_credits_held(Event::Applied(id(11)));
        pipe.ack(returned_b);
        // A still owns the new scale after its peer has been removed.
        pipe.send(Command::Change(id(12), Change::Resize(scaled_a, enlarged)));
        pipe.expect_event_with_credits_held(Event::Rejected(id(12)));
        pipe.send(Command::Change(id(13), Change::Resize(scaled_a, normal)));
        pipe.expect_event_with_credits_held(Event::Applied(id(13)));
        let restored = Surface {
            size: SizeGeneration::new(3).unwrap(),
            ..a
        };
        let final_a = first_at_scale(&mut pipe, returned_a, restored, false);
        pipe.ack(final_a);
        pipe.close();
    });
}
