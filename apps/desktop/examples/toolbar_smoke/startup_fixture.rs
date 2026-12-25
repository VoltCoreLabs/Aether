//! A local test child using ordinary AE01 packets and the real control FIFO.
//! A tiny generated frame is only protocol input, not a captured image.
use render_bridge::control::Control;
use std::io::{self, Read, Write};

pub(super) const PRE_AUDIT: char = 'P';
pub(super) const RELEASE: char = 'R';
pub(super) const POINTER_FENCES: [char; 3] = ['1', '2', '3'];
pub(super) const POINTER_TARGETS: [&str; 3] = ["Back", "Forward", "Reload"];
pub(super) const BEGIN_SHORTCUTS: char = 'K';
pub(super) const POST_AUDIT: char = 'C';
pub(super) const HOLDING: &str = "toolbar fixture: first frame held";
pub(super) const PRE_OK: &str = "toolbar fixture: held input audit passed";
// The real IPC boundary must make this synthetic title a single chrome line.
const PRE_OK_WIRE: &str = "toolbar fixture:\u{2067}held\u{2069}input\u{2028}audit\u{2029}passed";
pub(super) const LIVE: &str = "toolbar fixture: frame released";
pub(super) const POST_OK: &str = "toolbar fixture: ready input audit passed";

const EXPECTED: [Control; 7] = [
    Control::Back,
    Control::Forward,
    Control::Reload,
    Control::Reload, // Ctrl+R
    Control::Reload, // F5
    Control::Back,   // Alt+Left
    Control::Forward,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Held,
    Audited,
    Released,
    Checked,
}

fn event(output: &mut impl Write, value: &str) -> io::Result<()> {
    output.write_all(&render_bridge::event_header(value.len())?)?;
    output.write_all(value.as_bytes())?;
    output.flush()
}

fn title(output: &mut impl Write, value: &str) -> io::Result<()> {
    event(output, &format!("AETHER_TITLE={value}"))
}

fn frame(output: &mut impl Write) -> io::Result<()> {
    const WIDTH: u32 = 32;
    const HEIGHT: u32 = 18;
    let pixels = [40_u8, 60, 80, 255].repeat(WIDTH as usize * HEIGHT as usize);
    output.write_all(&render_bridge::frame_header(WIDTH, HEIGHT, pixels.len())?)?;
    output.write_all(&pixels)?;
    output.flush()
}

pub(super) fn serve(input: &mut impl Read, output: &mut impl Write) -> io::Result<()> {
    output.write_all(b"AE01\n")?;
    // Deliberately allow both history directions before readiness so the
    // normal history gate cannot make the startup test pass by itself.
    event(output, "AETHER_HISTORY=11")?;
    title(output, HOLDING)?;
    let mut state = State::Held;
    let mut received = 0;
    let mut clicks_audited = 0;
    let mut shortcuts = false;
    while let Some(command) = Control::read(input)? {
        match command {
            Control::Text(PRE_AUDIT) if state == State::Held => {
                state = State::Audited;
                title(output, PRE_OK_WIRE)?;
            }
            Control::Text(RELEASE) if state == State::Audited => {
                state = State::Released;
                frame(output)?;
                title(output, LIVE)?;
            }
            Control::Text(marker) if POINTER_FENCES.contains(&marker) => {
                let target = POINTER_TARGETS
                    .get(clicks_audited)
                    .unwrap_or(&"extra pointer");
                if state != State::Released
                    || POINTER_FENCES.get(clicks_audited) != Some(&marker)
                    || received != clicks_audited + 1
                {
                    return Err(io::Error::other(format!(
                        "ready pointer fence {target}: marker={marker:?}, audited={clicks_audited}, received={received}"
                    )));
                }
                clicks_audited += 1;
            }
            Control::Text(BEGIN_SHORTCUTS)
                if state == State::Released
                    && clicks_audited == POINTER_FENCES.len()
                    && received == clicks_audited
                    && !shortcuts =>
            {
                shortcuts = true;
            }
            Control::Text(POST_AUDIT)
                if state == State::Released && shortcuts && received == EXPECTED.len() =>
            {
                state = State::Checked;
                title(output, POST_OK)?;
            }
            Control::Back | Control::Forward | Control::Reload => {
                let expected = EXPECTED.get(received);
                if state != State::Released
                    || expected != Some(&command)
                    || (!shortcuts
                        && (clicks_audited == POINTER_FENCES.len() || received != clicks_audited))
                {
                    let source = if state != State::Released {
                        "outside ready input"
                    } else if shortcuts {
                        "shortcut"
                    } else {
                        POINTER_TARGETS
                            .get(clicks_audited)
                            .copied()
                            .unwrap_or("before shortcut boundary")
                    };
                    return Err(io::Error::other(format!(
                        "unexpected toolbar command at fixture index {received}: source={source}, got={command:?}, expected={expected:?}"
                    )));
                }
                received += 1;
            }
            Control::Resize(..) if matches!(state, State::Held | State::Audited) => {
                return Err(io::Error::other(
                    "viewport resize sent before first frame release",
                ));
            }
            Control::Focus(_) | Control::Resize(..) => {}
            _ => return Err(io::Error::other("unexpected toolbar startup fixture input")),
        }
    }
    if state != State::Checked {
        return Err(io::Error::other(
            "toolbar fixture stopped before both input audits",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use render_bridge::{Packet, handshake, read_packet};

    fn commands(controls: impl IntoIterator<Item = Control>) -> Vec<u8> {
        controls
            .into_iter()
            .flat_map(|control| control.encode().unwrap())
            .collect()
    }

    fn assert_title(wire: &mut &[u8], expected: &str) {
        assert!(matches!(
            read_packet(wire).unwrap(),
            Packet::Event(received) if received == format!("AETHER_TITLE={expected}")
        ));
    }

    #[test]
    fn held_audit_precedes_the_only_frame_and_ready_input_audit() {
        let input = commands(
            [Control::Text(PRE_AUDIT), Control::Text(RELEASE)]
                .into_iter()
                .chain([
                    Control::Resize(800, 440, 1.),
                    Control::Back,
                    Control::Text(POINTER_FENCES[0]),
                    Control::Forward,
                    Control::Text(POINTER_FENCES[1]),
                    Control::Reload,
                    Control::Text(POINTER_FENCES[2]),
                    Control::Text(BEGIN_SHORTCUTS),
                    Control::Focus(true),
                    Control::Reload,
                    Control::Reload,
                    Control::Back,
                    Control::Forward,
                    Control::Text(POST_AUDIT),
                ]),
        );
        let mut output = Vec::new();
        serve(&mut input.as_slice(), &mut output).unwrap();
        let mut wire = output.as_slice();
        handshake(&mut wire).unwrap();
        assert!(matches!(
            read_packet(&mut wire).unwrap(),
            Packet::Event(value) if value == "AETHER_HISTORY=11"
        ));
        assert_title(&mut wire, HOLDING);
        assert_title(&mut wire, PRE_OK_WIRE);
        assert!(matches!(
            read_packet(&mut wire).unwrap(),
            Packet::Frame { width: 32, height: 18, rgba } if rgba.len() == 32 * 18 * 4
        ));
        assert_title(&mut wire, LIVE);
        assert_title(&mut wire, POST_OK);
        assert!(wire.is_empty());
    }

    #[test]
    fn all_three_navigation_controls_are_errors_before_release() {
        for command in [Control::Back, Control::Forward, Control::Reload] {
            for audited in [false, true] {
                let input = commands(
                    audited
                        .then_some(Control::Text(PRE_AUDIT))
                        .into_iter()
                        .chain([command.clone()]),
                );
                let mut output = Vec::new();
                assert!(serve(&mut input.as_slice(), &mut output).is_err());
                let mut wire = output.as_slice();
                handshake(&mut wire).unwrap();
                assert!(matches!(read_packet(&mut wire).unwrap(), Packet::Event(_)));
                assert_title(&mut wire, HOLDING);
                if audited {
                    assert_title(&mut wire, PRE_OK_WIRE);
                }
                assert!(wire.is_empty(), "the fixture emitted a premature frame");
            }
        }
    }

    #[test]
    fn a_held_viewport_measurement_must_not_send_resize() {
        for audited in [false, true] {
            let input = commands(
                audited
                    .then_some(Control::Text(PRE_AUDIT))
                    .into_iter()
                    .chain([Control::Resize(800, 440, 1.)]),
            );
            let mut output = Vec::new();
            let error = serve(&mut input.as_slice(), &mut output).unwrap_err();
            assert_eq!(
                error.to_string(),
                "viewport resize sent before first frame release"
            );
        }
    }

    #[test]
    fn ready_pointer_fence_identifies_a_miss_before_a_later_reload() {
        for (events, clue) in [
            (
                vec![Control::Text(POINTER_FENCES[0]), Control::Reload],
                "ready pointer fence Back",
            ),
            (
                vec![Control::Reload, Control::Text(POINTER_FENCES[0])],
                "source=Back, got=Reload",
            ),
            (
                vec![
                    Control::Back,
                    Control::Text(POINTER_FENCES[0]),
                    Control::Text(POINTER_FENCES[1]),
                ],
                "ready pointer fence Forward",
            ),
        ] {
            let input = commands(
                [Control::Text(PRE_AUDIT), Control::Text(RELEASE)]
                    .into_iter()
                    .chain(events),
            );
            let mut output = Vec::new();
            let error = serve(&mut input.as_slice(), &mut output).unwrap_err();
            assert!(error.to_string().contains(clue), "{error}");
        }
    }

    #[test]
    fn shortcut_commands_cannot_arrive_before_the_boundary() {
        let input = commands([
            Control::Text(PRE_AUDIT),
            Control::Text(RELEASE),
            Control::Back,
            Control::Text(POINTER_FENCES[0]),
            Control::Forward,
            Control::Text(POINTER_FENCES[1]),
            Control::Reload,
            Control::Text(POINTER_FENCES[2]),
            Control::Reload,
        ]);
        let mut output = Vec::new();
        let error = serve(&mut input.as_slice(), &mut output).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("source=before shortcut boundary"),
            "{error}"
        );
    }

    #[test]
    fn skipping_the_held_audit_or_omitting_any_ready_action_does_not_pass() {
        for input in [
            commands([Control::Text(RELEASE)]),
            commands([
                Control::Text(PRE_AUDIT),
                Control::Text(RELEASE),
                Control::Text(POST_AUDIT),
            ]),
            commands([
                Control::Text(PRE_AUDIT),
                Control::Text(RELEASE),
                Control::Reload,
            ]),
        ] {
            let mut output = Vec::new();
            assert!(serve(&mut input.as_slice(), &mut output).is_err());
        }
    }
}
