use super::{
    Change, Command, Event, Extent, FIXED, HostPacket, Pipe, RequestId, Slot, Viewport, next_frame,
    run_host, split, start_card_layout, surface,
};

#[test]
fn actual_ae02_eof_finishes_while_resize_waits_for_an_old_ack() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let open = RequestId::new(1).unwrap();
        pipe.send(Command::Change(open, Change::Open(a.view)));
        pipe.until_event(Event::Applied(open));

        let old = loop {
            let frame = next_frame(&mut pipe);
            assert_eq!(frame.key().tag.surface, a);
            assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
            if start_card_layout(&frame) {
                break frame;
            }
            pipe.ack(frame);
        };
        let bytes = old.extent().rgba_bytes();
        let resize = RequestId::new(2).unwrap();
        let wide = Viewport::new(Extent::new(640, 90).unwrap(), 1.).unwrap();
        pipe.send(Command::Change(resize, Change::Resize(a, wide)));
        pipe.expect_event_with_credits_held(Event::Applied(resize));
        assert_eq!(pipe.credits.in_flight_bytes(), bytes);

        // Keep the original lease throughout EOF and do not send FrameAck.
        // Resize was accepted, but the host cannot reserve this slot again.
        let Pipe {
            input,
            mut output,
            mut credits,
            ..
        } = pipe;
        drop(input);
        while let Some(packet) =
            split::read_host_packet(&mut output, &mut credits).expect("valid AE02 output until EOF")
        {
            assert!(
                matches!(packet, HostPacket::Event(_)),
                "resize must not publish a frame without the old ACK"
            );
        }
        assert_eq!(credits.in_flight_bytes(), bytes);
        drop(old);
        // run_host also requires the owned child to exit successfully.
    });
}
