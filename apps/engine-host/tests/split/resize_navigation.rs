use super::*;
use render_bridge::split::BuiltinPage;

// A held credit is an actual host barrier, not a race against a clock. Page
// events still run; neither a second frame nor an early About URL is valid.
fn expect_blocked_phase(pipe: &mut Pipe, expected: Event, surface: Surface, start: &str) {
    loop {
        match pipe.next() {
            HostPacket::Event(message) if message.body == expected => return,
            HostPacket::Event(message) => match message.body {
                Event::Page(p) if p.field == PageField::Url => {
                    assert_eq!(p.view, surface.view);
                    assert_eq!(p.text(), start);
                }
                Event::Applied(_) | Event::Rejected(_) => panic!("unexpected command reply"),
                _ => {}
            },
            HostPacket::Frame(_) => panic!("frame without an available slot credit"),
        }
    }
}

#[test]
fn actual_ae02_navigates_once_after_the_matching_resize_frame() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let id = |n| RequestId::new(n).unwrap();
        let a = surface(Slot::A);
        pipe.send(Command::Change(id(1), Change::Open(a.view)));

        let (mut opened, mut start, mut old) = (false, None, None);
        while !opened || start.is_none() || old.is_none() {
            match pipe.next() {
                HostPacket::Event(m) => match m.body {
                    Event::Applied(r) if r == id(1) => opened = true,
                    Event::Page(p) if p.field == PageField::Url => {
                        assert_eq!(p.view, a.view);
                        assert!(is_start(p.text()));
                        start = Some(p.text().to_owned());
                    }
                    Event::Rejected(_) => panic!("open rejected"),
                    _ => {}
                },
                HostPacket::Frame(f) => {
                    assert_eq!(f.key().tag.surface, a);
                    if start_card_layout(&f) {
                        assert!(old.replace(f).is_none());
                    } else {
                        pipe.ack(f);
                    }
                }
            }
        }
        let start = start.unwrap();
        let about = format!("{start}about");
        let old = old.unwrap();
        let old_sequence = old.key().tag.sequence;
        let wide = Viewport::new(Extent::new(640, 90).unwrap(), 1.).unwrap();
        pipe.send(Command::Change(id(2), Change::Resize(a, wide)));
        expect_blocked_phase(&mut pipe, Event::Applied(id(2)), a, &start);
        pipe.send(Command::Navigate(id(3), a.view, BuiltinPage::About));
        expect_blocked_phase(&mut pipe, Event::Rejected(id(3)), a, &start);
        assert_eq!(pipe.credits.in_flight_bytes(), old.extent().rgba_bytes());

        pipe.ack(old);
        let resized = Surface {
            view: a.view,
            size: SizeGeneration::new(a.size.get() + 1).unwrap(),
        };
        let fenced = loop {
            match pipe.next() {
                HostPacket::Frame(f) => break f,
                HostPacket::Event(m) => match m.body {
                    Event::Page(p) if p.field == PageField::Url => {
                        assert_eq!(p.view, a.view);
                        assert_eq!(p.text(), start);
                    }
                    Event::Applied(_) | Event::Rejected(_) => panic!("unsolicited reply"),
                    _ => {}
                },
            }
        };
        assert_eq!(fenced.key().tag.surface, resized);
        assert!(fenced.key().tag.sequence > old_sequence);
        assert_eq!(fenced.extent(), wide.extent());
        assert!(reflowed_card(&fenced) && !about_badge(&fenced));
        pipe.ack(fenced);

        // Only this new command can be accepted; Rejected is never an auto-retry.
        pipe.send(Command::Navigate(id(4), a.view, BuiltinPage::About));
        let (mut applied, mut saw_url, mut saw_pixels) = (false, false, false);
        while !(applied && saw_url && saw_pixels) {
            match pipe.next() {
                HostPacket::Event(m) => match m.body {
                    Event::Applied(r) if r == id(4) => {
                        assert!(!applied);
                        applied = true;
                    }
                    Event::Page(p) if p.field == PageField::Url => {
                        assert_eq!(p.view, a.view);
                        assert_eq!(p.text(), about);
                        saw_url = true;
                    }
                    Event::Applied(_) | Event::Rejected(_) => panic!("unexpected response"),
                    _ => {}
                },
                HostPacket::Frame(f) => {
                    assert_eq!(f.key().tag.surface, resized);
                    assert_eq!(f.extent(), wide.extent());
                    saw_pixels |= about_badge(&f);
                    pipe.ack(f);
                }
            }
        }
        pipe.close();
    });
}
