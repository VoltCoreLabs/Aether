use super::{
    Change, Command, Event, Focus, FocusGeneration, Frame, HostPacket, PageField, Pipe, RequestId,
    Slot, View, is_start, link, painted, pointer, run_host, surface,
};
use render_bridge::split::{BindingGeneration, BuiltinPage, HistoryDirection};

fn next_url(pipe: &mut Pipe) -> (View, String) {
    loop {
        match pipe.next() {
            HostPacket::Event(event) => {
                if let Event::Page(page) = event.body
                    && page.field == PageField::Url
                {
                    return (page.view, page.text().to_owned());
                }
            }
            HostPacket::Frame(frame) => pipe.ack(frame),
        }
    }
}

pub(super) fn click_start_link(pipe: &mut Pipe, first: Frame, focus: FocusGeneration) {
    let target = first.key().tag.surface;
    let mut point = link(&first);
    pipe.ack(first);
    // At 320×180 the existing built-in link can be below the fold. Use real
    // input and the same pixel hit-test as the existing host smoke.
    if point.is_none() {
        pointer(pipe, target, focus, b'W', 75., 125., -420.);
    }
    while point.is_none() {
        if let HostPacket::Frame(frame) = pipe.next() {
            assert_eq!(frame.key().tag.surface, target);
            point = link(&frame);
            pipe.ack(frame);
        }
    }
    let (x, y) = point.unwrap();
    for action in [b'M', b'D', b'U'] {
        pointer(pipe, target, focus, action, x, y, 0.);
    }
}

#[test]
fn actual_ae02_history_traverses_only_the_selected_exact_view() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let mut a = surface(Slot::A);
        a.view.generation = BindingGeneration::new(2).unwrap();
        let b = surface(Slot::B);
        let id = |n| RequestId::new(n).unwrap();
        pipe.send(Command::Change(id(1), Change::Open(a.view)));
        pipe.until_event(Event::Applied(id(1)));
        let (mut start, mut first) = (None, None);
        while start.is_none() || first.is_none() {
            match pipe.next() {
                HostPacket::Event(event) => {
                    if let Event::Page(page) = event.body
                        && page.field == PageField::Url
                    {
                        assert_eq!(page.view, a.view);
                        assert!(is_start(page.text()));
                        start = Some(page.text().to_owned());
                    }
                }
                HostPacket::Frame(frame) => {
                    assert_eq!(frame.key().tag.surface, a);
                    if painted(&frame) {
                        assert!(first.replace(frame).is_none());
                    } else {
                        pipe.ack(frame);
                    }
                }
            }
        }
        let start = start.unwrap();
        let about = format!("{start}about");

        let focus = Focus {
            generation: FocusGeneration::new(1).unwrap(),
            target: Some(a.view),
        };
        pipe.send(Command::SetFocus(focus));
        pipe.expect_event_with_credits_held(Event::FocusConfirmed(focus));
        click_start_link(&mut pipe, first.unwrap(), focus.generation);
        assert_eq!(next_url(&mut pipe), (a.view, about.clone()));

        let chrome = Focus {
            generation: FocusGeneration::new(2).unwrap(),
            target: None,
        };
        pipe.send(Command::SetFocus(chrome));
        pipe.until_event(Event::FocusConfirmed(chrome));
        pipe.send(Command::History(id(2), a.view, HistoryDirection::Back));
        pipe.until_event(Event::Applied(id(2)));
        assert_eq!(next_url(&mut pipe), (a.view, start.clone()));

        // B starts with no Back or Forward. Its initial URL can arrive
        // before or after selection; no claim about the first returned frame.
        pipe.send(Command::Change(id(3), Change::Open(b.view)));
        pipe.until_event(Event::Applied(id(3)));
        pipe.send(Command::Change(id(4), Change::Select(b.view)));
        let (mut selected, mut started) = (false, false);
        while !selected || !started {
            match pipe.next() {
                HostPacket::Event(event) => match event.body {
                    Event::Applied(request) if request == id(4) => selected = true,
                    Event::Page(page) if page.field == PageField::Url => {
                        assert_eq!(page.view, b.view);
                        assert_eq!(page.text(), start);
                        started = true;
                    }
                    _ => {}
                },
                HostPacket::Frame(frame) => pipe.ack(frame),
            }
        }
        for (request, view, direction) in [
            (id(5), a.view, HistoryDirection::Forward),
            (id(6), b.view, HistoryDirection::Back),
            (id(7), b.view, HistoryDirection::Forward),
        ] {
            pipe.send(Command::History(request, view, direction));
            pipe.until_event(Event::Rejected(request));
        }

        pipe.send(Command::Change(id(8), Change::Select(a.view)));
        pipe.until_event(Event::Applied(id(8)));
        let old_binding = View {
            generation: BindingGeneration::new(1).unwrap(),
            ..a.view
        };
        for (request, view) in [(id(7), a.view), (id(9), old_binding)] {
            pipe.send(Command::History(request, view, HistoryDirection::Forward));
            pipe.until_event(Event::Rejected(request));
        }
        pipe.send(Command::History(id(10), a.view, HistoryDirection::Forward));
        pipe.until_event(Event::Applied(id(10)));
        assert_eq!(next_url(&mut pipe), (a.view, about));
        pipe.close();
    });
}

#[test]
fn actual_ae02_builtin_navigation_targets_only_the_current_selected_view() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let a = surface(Slot::A).view;
        let previous_b = surface(Slot::B).view;
        let b = View {
            generation: BindingGeneration::new(previous_b.generation.get() + 1).unwrap(),
            ..previous_b
        };
        let id = |n| RequestId::new(n).unwrap();
        pipe.send(Command::Change(id(1), Change::Open(a)));
        pipe.until_event(Event::Applied(id(1)));
        let (opened, start) = next_url(&mut pipe);
        assert_eq!(opened, a);
        assert!(is_start(&start));
        let about = format!("{start}about");

        // No keyboard focus request: an owned toolbar action can navigate.
        pipe.send(Command::Navigate(id(2), a, BuiltinPage::About));
        pipe.until_event(Event::Applied(id(2)));
        assert_eq!(next_url(&mut pipe), (a, about.clone()));

        pipe.send(Command::Change(id(3), Change::Open(b)));
        pipe.until_event(Event::Applied(id(3)));
        // The peer may commit its initial page only after becoming visible.
        pipe.send(Command::Change(id(4), Change::Select(b)));
        let (mut selected, mut committed) = (false, false);
        while !selected || !committed {
            match pipe.next() {
                HostPacket::Event(event) => match event.body {
                    Event::Applied(request) if request == id(4) => selected = true,
                    Event::Page(page) if page.field == PageField::Url => {
                        assert_eq!(page.view, b);
                        assert_eq!(page.text(), start);
                        committed = true;
                    }
                    _ => {}
                },
                HostPacket::Frame(frame) => pipe.ack(frame),
            }
        }
        for (request, view, page) in [
            (id(4), b, BuiltinPage::About),
            (id(5), a, BuiltinPage::Start),
            (id(6), previous_b, BuiltinPage::About),
        ] {
            pipe.send(Command::Navigate(request, view, page));
            pipe.until_event(Event::Rejected(request));
        }
        pipe.send(Command::Navigate(id(7), b, BuiltinPage::About));
        pipe.until_event(Event::Applied(id(7)));
        assert_eq!(next_url(&mut pipe), (b, about.clone()));
        pipe.send(Command::Navigate(id(8), b, BuiltinPage::Start));
        pipe.until_event(Event::Applied(id(8)));
        assert_eq!(next_url(&mut pipe), (b, start.clone()));

        // A still has its own About history; rejected work on hidden A did not run.
        pipe.send(Command::Change(id(9), Change::Select(a)));
        pipe.until_event(Event::Applied(id(9)));
        pipe.send(Command::History(id(10), a, HistoryDirection::Back));
        pipe.until_event(Event::Applied(id(10)));
        assert_eq!(next_url(&mut pipe), (a, start));
        pipe.close();
    });
}
