use super::*;

const WINDOWED: (u32, u32) = (960, 640);

fn request(id: u64) -> RequestId {
    RequestId::new(id).unwrap()
}

fn extent() -> Extent {
    Extent::new(WINDOWED.0, WINDOWED.1).unwrap()
}

fn windowed_card(frame: &Frame) -> bool {
    if frame.extent() != extent() || !painted(frame) {
        return false;
    }
    // Real CSS layout: a centered 560px card has canvas at x=190/770,
    // with blank card fill at x=220/740 beyond both its rounded corners
    // and text. Stretching or padding the old 320px card fails this proof.
    let row = (WINDOWED.0 * WINDOWED.1 / 2 * 4) as usize;
    let pixel = |x: usize| &frame.rgba()[row + x * 4..row + x * 4 + 4];
    pixel(190) == &frame.rgba()[..4]
        && pixel(220) == [255; 4]
        && pixel(740) == [255; 4]
        && pixel(770) == &frame.rgba()[..4]
}

fn full_frame(
    pipe: &mut Pipe,
    expected: Surface,
    first_must_be_ready: bool,
    mut awaiting: Option<Event>,
) -> Frame {
    let mut ready = None;
    while ready.is_none() || awaiting.is_some() {
        match pipe.next() {
            HostPacket::Event(event) if awaiting.as_ref() == Some(&event.body) => {
                awaiting = None;
            }
            HostPacket::Event(_) => {}
            HostPacket::Frame(frame) => {
                assert_eq!(frame.key().tag.surface, expected);
                assert_eq!(frame.extent(), extent());
                if windowed_card(&frame) {
                    assert!(ready.replace(frame).is_none());
                } else {
                    assert!(
                        !first_must_be_ready,
                        "first resized frame was not the full layout"
                    );
                    pipe.ack(frame);
                }
            }
        }
    }
    ready.unwrap()
}

#[test]
fn actual_ae02_windowed_local_resize_and_reopen_keep_exact_content_extent() {
    run_host(
        &["--stream", "--split-v2", "--local-tab-content"],
        |input, output| {
            let bytes = NonZeroUsize::new(4_915_200).unwrap();
            let mut pipe = Pipe::with_budget(input, output, bytes);
            let a = surface(Slot::A);
            let b = surface(Slot::B);
            let resize_a = |id, size, scale| {
                Command::Change(
                    request(id),
                    Change::Resize(a, Viewport::new(size, scale).unwrap()),
                )
            };

            pipe.send(Command::Change(request(1), Change::Open(a.view)));
            let (mut committed, mut loaded, mut first) = (false, false, None);
            while first.is_none() || !committed || !loaded {
                match pipe.next() {
                    HostPacket::Event(event) => {
                        if let Event::Page(page) = event.body {
                            assert_eq!(page.view, a.view);
                            committed |= page.field == PageField::Url && is_start(page.text());
                            loaded |= page.field == PageField::Load && page.text() == "Complete";
                        }
                    }
                    HostPacket::Frame(frame) => {
                        assert_eq!(frame.key().tag.surface, a);
                        if start_card_layout(&frame) {
                            assert!(first.replace(frame).is_none());
                        } else {
                            pipe.ack(frame);
                        }
                    }
                }
            }
            let first = first.unwrap();
            pipe.send(resize_a(2, Extent::new(960, 641).unwrap(), 1.));
            pipe.expect_event_with_credits_held(Event::Rejected(request(2)));
            pipe.send(resize_a(3, extent(), 1.25));
            pipe.expect_event_with_credits_held(Event::Rejected(request(3)));
            pipe.send(resize_a(4, extent(), 1.));
            pipe.expect_event_with_credits_held(Event::Applied(request(4)));
            pipe.ack(first);
            let wide_a = Surface {
                size: SizeGeneration::new(2).unwrap(),
                ..a
            };
            let frame_a = full_frame(&mut pipe, wide_a, true, None);

            pipe.send(Command::Change(request(5), Change::Open(b.view)));
            pipe.expect_event_with_credits_held(Event::Applied(request(5)));
            pipe.send(Command::Change(request(6), Change::SetSplit(true)));
            pipe.expect_event_with_credits_held(Event::Rejected(request(6)));
            pipe.send(Command::Change(request(7), Change::Select(b.view)));
            let frame_b = full_frame(&mut pipe, b, false, Some(Event::Applied(request(7))));

            pipe.send(Command::Change(request(8), Change::Close(b.view)));
            pipe.expect_event_with_credits_held(Event::Applied(request(8)));
            pipe.send(Command::Change(request(9), Change::Close(a.view)));
            pipe.expect_event_with_credits_held(Event::Applied(request(9)));
            let reopened = Surface {
                view: View {
                    generation: BindingGeneration::new(a.view.generation.get() + 1).unwrap(),
                    ..a.view
                },
                ..a
            };
            pipe.send(Command::Change(request(10), Change::Open(reopened.view)));
            pipe.expect_event_with_credits_held(Event::Applied(request(10)));
            pipe.ack(frame_b);
            pipe.send(Command::Change(request(11), Change::Select(a.view)));
            pipe.expect_event_with_credits_held(Event::Rejected(request(11)));
            pipe.ack(frame_a);
            let reopened_frame = full_frame(&mut pipe, reopened, false, None);
            pipe.ack(reopened_frame);
            pipe.close();
        },
    );
}
