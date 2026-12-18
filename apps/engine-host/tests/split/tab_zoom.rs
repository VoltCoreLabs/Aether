use super::{
    BindingGeneration, Change, Command, Event, FIXED, Frame, HostPacket, PageField, Pipe,
    RequestId, SizeGeneration, Slot, Surface, is_start, run_host, surface,
};
use render_bridge::split::BuiltinPage;

fn start_url(pipe: &mut Pipe, target: Surface, request: RequestId) -> String {
    let (mut applied, mut complete, mut url) = (false, false, None);
    while !applied || !complete || url.is_none() {
        match pipe.next() {
            HostPacket::Frame(frame) => pipe.ack(frame),
            HostPacket::Event(event) => match event.body {
                Event::Applied(id) if id == request => applied = true,
                Event::Rejected(id) if id == request => panic!("start request rejected"),
                Event::Page(page) if page.view == target.view => {
                    if page.field == PageField::Url {
                        assert!(is_start(page.text()));
                        url = Some(page.text().to_owned());
                    }
                    complete |= page.field == PageField::Load && page.text() == "Complete";
                }
                _ => {}
            },
        }
    }
    url.unwrap()
}

#[derive(Clone, Copy)]
struct Badge {
    sequence: u64,
    left: usize,
}

fn badge_left(frame: &Frame) -> Option<usize> {
    const STRIDE: usize = FIXED.0 as usize * 4;
    const TINT: [u8; 4] = [232, 225, 250, 255];
    // Read the flat CSS fill, not the font. The built-in About badge moves
    // right as its CSS padding scales; no other matching fill is in this region.
    frame.rgba().as_chunks::<STRIDE>().0[24..120]
        .iter()
        .filter_map(|row| {
            row.as_chunks::<4>().0[..140]
                .windows(12)
                .position(|run| run.iter().all(|pixel| *pixel == TINT))
        })
        .min()
}

fn observe_about(
    pipe: &mut Pipe,
    target: Surface,
    request: RequestId,
    route: Option<&str>,
    after: u64,
    accept: impl Fn(usize) -> bool,
) -> Badge {
    let (mut applied, mut committed, mut complete) = (false, route.is_none(), route.is_none());
    let mut badge = None;
    while !applied || !committed || !complete || badge.is_none() {
        match pipe.next() {
            HostPacket::Frame(frame) => {
                let tag = frame.key().tag;
                if tag.surface == target && tag.sequence.get() > after {
                    assert_eq!((frame.extent().width(), frame.extent().height()), FIXED);
                    if let Some(left) = badge_left(&frame).filter(|&left| accept(left)) {
                        badge = Some(Badge {
                            sequence: tag.sequence.get(),
                            left,
                        });
                    }
                }
                pipe.ack(frame);
            }
            HostPacket::Event(event) => match event.body {
                Event::Applied(id) if id == request => applied = true,
                Event::Rejected(id) if id == request => panic!("owned request {id:?} rejected"),
                Event::Page(page) if page.view == target.view => {
                    if page.field == PageField::Url
                        && let Some(route) = route
                    {
                        assert_eq!(page.text(), route);
                        committed = true;
                    }
                    complete |= page.field == PageField::Load && page.text() == "Complete";
                }
                _ => {}
            },
        }
    }
    badge.unwrap()
}

fn reject_zoom(pipe: &mut Pipe, request: RequestId, target: Surface) {
    pipe.send(Command::Change(request, Change::PageZoom(target, 150)));
    loop {
        match pipe.next() {
            HostPacket::Frame(frame) => pipe.ack(frame),
            HostPacket::Event(event) => match event.body {
                Event::Rejected(id) if id == request => return,
                Event::Applied(id) if id == request => panic!("wrong surface or replay zoomed"),
                _ => {}
            },
        }
    }
}

#[test]
fn actual_ae02_page_zoom_changes_only_the_selected_exact_viewport() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A);
        let mut b = surface(Slot::B);
        let stale_b = b;
        b.view.generation = BindingGeneration::new(2).unwrap();
        let other_size_b = Surface {
            size: SizeGeneration::new(2).unwrap(),
            ..b
        };
        let id = |n| RequestId::new(n).unwrap();

        pipe.send(Command::Change(id(1), Change::Open(a.view)));
        let start = start_url(&mut pipe, a, id(1));
        let about = format!("{start}about");
        pipe.send(Command::Navigate(id(2), a.view, BuiltinPage::About));
        let a_before = observe_about(&mut pipe, a, id(2), Some(&about), 0, |_| true);

        pipe.send(Command::Change(id(3), Change::Open(b.view)));
        pipe.send(Command::Change(id(4), Change::Select(b.view)));
        assert_eq!(start_url(&mut pipe, b, id(4)), start);
        pipe.send(Command::Navigate(id(5), b.view, BuiltinPage::About));
        let b_before = observe_about(&mut pipe, b, id(5), Some(&about), 0, |_| true);

        for (request, target) in [
            (id(5), b),
            (id(6), a),
            (id(7), stale_b),
            (id(8), other_size_b),
        ] {
            reject_zoom(&mut pipe, request, target);
        }

        pipe.send(Command::Change(id(9), Change::Select(a.view)));
        let a_unmodified = observe_about(&mut pipe, a, id(9), None, a_before.sequence, |_| true);
        assert!(
            a_unmodified.left.abs_diff(a_before.left) <= 2,
            "hidden A was zoomed"
        );

        // No SetFocus: a toolbar action must work without web keyboard focus.
        pipe.send(Command::Change(id(10), Change::PageZoom(a, 150)));
        let zoomed = observe_about(&mut pipe, a, id(10), None, a_unmodified.sequence, |left| {
            left > a_unmodified.left + 8
        });

        pipe.send(Command::Change(id(11), Change::Select(b.view)));
        let b_after = observe_about(&mut pipe, b, id(11), None, b_before.sequence, |_| true);
        assert!(
            b_after.left.abs_diff(b_before.left) <= 2,
            "B inherited unrelated zoom"
        );

        pipe.send(Command::Change(id(12), Change::Select(a.view)));
        let a_retained = observe_about(&mut pipe, a, id(12), None, zoomed.sequence, |_| true);
        assert!(
            a_retained.left.abs_diff(zoomed.left) <= 2,
            "selection lost A zoom"
        );
        pipe.send(Command::Change(id(13), Change::PageZoom(a, 100)));
        observe_about(&mut pipe, a, id(13), None, a_retained.sequence, |left| {
            left.abs_diff(a_before.left) <= 2
        });
        pipe.close();
    });
}
