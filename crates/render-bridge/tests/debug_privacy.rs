use render_bridge::split::{
    self, BindingGeneration, Event, Extent, FrameCredits, FrameKey, FrameSequence, FrameTag,
    HostPacket, Message, PageEvent, PageField, SessionId, SizeGeneration, Slot, Surface, View,
};
use std::num::NonZeroUsize;

fn session() -> SessionId {
    SessionId::new(1).unwrap()
}
fn view() -> View {
    View {
        slot: Slot::A,
        generation: BindingGeneration::new(1).unwrap(),
    }
}
fn credits() -> FrameCredits {
    FrameCredits::new(session(), NonZeroUsize::new(16).unwrap())
}
fn decode(mut bytes: &[u8]) -> HostPacket {
    split::read_host_packet(&mut bytes, &mut credits())
        .unwrap()
        .unwrap()
}

fn page_record(field: PageField, content: &str) -> HostPacket {
    let message = Message {
        session: session(),
        body: Event::Page(PageEvent::new(view(), field, content.into()).unwrap()),
    };
    let mut wire = Vec::new();
    split::write_event(&mut wire, &message).unwrap();
    let packet = decode(&wire);
    let HostPacket::Event(Message {
        body: Event::Page(page),
        ..
    }) = &packet
    else {
        panic!("expected page")
    };
    assert_eq!(page.text(), content);
    packet
}

#[test]
fn normal_page_records_round_trip_but_diagnostics_do_not_reveal_title_or_url() {
    for (field, first, second, tag) in [
        (
            PageField::Url,
            "https://one.invalid/synthetic-token-a",
            "https://two.invalid/fixture-b",
            "Url",
        ),
        (
            PageField::Title,
            "Fixture title Alpha",
            "Fixture Beta",
            "Title",
        ),
    ] {
        let a = page_record(field, first);
        let b = page_record(field, second);
        for (one, two) in [
            (format!("{a:?}"), format!("{b:?}")),
            (format!("{a:#?}"), format!("{b:#?}")),
        ] {
            assert!(one.contains(tag) && one.contains("View"));
            assert!(!one.contains(first));
            assert_eq!(one, two);
        }
    }
}

fn frame_record(pixels: &[u8; 8]) -> HostPacket {
    let key = FrameKey {
        session: session(),
        tag: FrameTag {
            surface: Surface {
                view: view(),
                size: SizeGeneration::new(1).unwrap(),
            },
            sequence: FrameSequence::new(1).unwrap(),
        },
    };
    let mut wire = Vec::new();
    split::write_frame(
        &mut wire,
        &mut credits(),
        key,
        Extent::new(2, 1).unwrap(),
        pixels,
    )
    .unwrap();
    let packet = decode(&wire);
    let HostPacket::Frame(frame) = &packet else {
        panic!("expected frame")
    };
    assert_eq!(frame.rgba(), pixels);
    packet
}

#[test]
fn normal_frame_records_preserve_pixels_but_only_metadata_affects_debug() {
    let a = frame_record(&[197, 193, 189, 181, 173, 167, 163, 157]);
    let b = frame_record(&[31, 29, 23, 19, 17, 13, 11, 7]);
    for (one, two) in [
        (format!("{a:?}"), format!("{b:?}")),
        (format!("{a:#?}"), format!("{b:#?}")),
    ] {
        assert!(one.contains("FrameKey") && one.contains("Extent"));
        assert!(!one.contains("197"));
        assert_eq!(one, two);
    }
}
