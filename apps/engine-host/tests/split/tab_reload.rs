use super::{
    Change, Command, Event, Focus, FocusGeneration, Frame, HostPacket, PageField, Pipe, RequestId,
    Slot, Surface, View, is_start, painted, run_host, surface, tab_history::click_start_link,
};
use render_bridge::split::{BindingGeneration, HistoryDirection};

fn initial_frame(pipe: &mut Pipe, target: Surface) -> (String, Frame) {
    let (mut url, mut complete, mut frame) = (None, false, None);
    while url.is_none() || !complete || frame.is_none() {
        match pipe.next() {
            HostPacket::Event(event) => {
                if let Event::Page(page) = event.body
                    && page.view == target.view
                {
                    if page.field == PageField::Url {
                        assert!(is_start(page.text()));
                        url = Some(page.text().to_owned());
                    }
                    complete |= page.field == PageField::Load && page.text() == "Complete";
                }
            }
            HostPacket::Frame(pixels) => {
                assert_eq!(pixels.key().tag.surface, target);
                if frame.is_none() && painted(&pixels) {
                    frame = Some(pixels);
                } else {
                    pipe.ack(pixels);
                }
            }
        }
    }
    (url.unwrap(), frame.unwrap())
}

enum Observation {
    Loaded,
    Reloaded,
    Committed,
}

fn observe(
    pipe: &mut Pipe,
    view: View,
    url: &str,
    request: Option<RequestId>,
    observation: Observation,
) {
    let mut applied = request.is_none();
    let mut committed = matches!(observation, Observation::Reloaded);
    let mut complete = matches!(observation, Observation::Committed);
    while !applied || !committed || !complete {
        match pipe.next() {
            HostPacket::Frame(frame) => pipe.ack(frame),
            HostPacket::Event(event) => match event.body {
                Event::Applied(id) if request == Some(id) => applied = true,
                Event::Rejected(id) if request == Some(id) => {
                    panic!("owned request {id:?} rejected")
                }
                Event::Page(page) if page.view == view => match page.field {
                    PageField::Url => {
                        assert_eq!(page.text(), url);
                        committed = true;
                    }
                    PageField::Load if page.text() == "Complete" => complete = true,
                    _ => {}
                },
                _ => {}
            },
        }
    }
}

fn reject_without_load(pipe: &mut Pipe, request: RequestId) {
    loop {
        match pipe.next() {
            HostPacket::Frame(frame) => pipe.ack(frame),
            HostPacket::Event(event) => match event.body {
                Event::Rejected(id) if id == request => return,
                Event::Applied(id) if id == request => panic!("unexpected reload dispatch"),
                Event::Page(page) if page.field == PageField::Load => {
                    panic!("unexpected load while checking a rejected reload");
                }
                _ => {}
            },
        }
    }
}

#[test]
fn actual_ae02_reload_preserves_the_previous_entry_of_the_selected_local_view() {
    run_host(&["--stream", "--split-v2"], |input, output| {
        let mut pipe = Pipe::open(input, output);
        let mut a = surface(Slot::A);
        let previous_a = a.view;
        a.view.generation = BindingGeneration::new(previous_a.generation.get() + 1).unwrap();
        let b = surface(Slot::B).view;
        let id = |n| RequestId::new(n).unwrap();

        pipe.send(Command::Change(id(1), Change::Open(a.view)));
        pipe.until_event(Event::Applied(id(1)));
        let (start, first) = initial_frame(&mut pipe, a);
        let about = format!("{start}about");
        let focus = Focus {
            generation: FocusGeneration::new(1).unwrap(),
            target: Some(a.view),
        };
        pipe.send(Command::SetFocus(focus));
        pipe.expect_event_with_credits_held(Event::FocusConfirmed(focus));
        click_start_link(&mut pipe, first, focus.generation);
        observe(&mut pipe, a.view, &about, None, Observation::Loaded);

        pipe.send(Command::Change(id(2), Change::Open(b)));
        pipe.until_event(Event::Applied(id(2)));
        pipe.send(Command::Change(id(3), Change::Select(b)));
        observe(&mut pipe, b, &start, Some(id(3)), Observation::Loaded);
        pipe.send(Command::Change(id(4), Change::Select(a.view)));
        pipe.until_event(Event::Applied(id(4)));

        for (request, target) in [(id(4), a.view), (id(5), b), (id(6), previous_a)] {
            pipe.send(Command::Change(request, Change::Reload(target)));
            reject_without_load(&mut pipe, request);
        }

        // The preceding loads are drained. Applied on its own would not pass.
        pipe.send(Command::Change(id(7), Change::Reload(a.view)));
        observe(
            &mut pipe,
            a.view,
            &about,
            Some(id(7)),
            Observation::Reloaded,
        );
        pipe.send(Command::History(id(8), a.view, HistoryDirection::Back));
        observe(
            &mut pipe,
            a.view,
            &start,
            Some(id(8)),
            Observation::Committed,
        );
        pipe.close();
    });
}
