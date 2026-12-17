//! A local test child using ordinary AE01 packets and the real control FIFO.
//! A tiny generated frame is only protocol input, not a captured image.
use render_bridge::control::Control;
use std::io::{self, Read, Write};

pub(super) const PRE_AUDIT: char = 'P';
pub(super) const RELEASE: char = 'R';
pub(super) const POST_AUDIT: char = 'C';
pub(super) const HOLDING: &str = "toolbar fixture: first frame held";
pub(super) const PRE_OK: &str = "toolbar fixture: held input audit passed";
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
    while let Some(command) = Control::read(input)? {
        match command {
            Control::Text(PRE_AUDIT) if state == State::Held => {
                state = State::Audited;
                title(output, PRE_OK)?;
            }
            Control::Text(RELEASE) if state == State::Audited => {
                state = State::Released;
                frame(output)?;
                title(output, LIVE)?;
            }
            Control::Text(POST_AUDIT) if state == State::Released && received == EXPECTED.len() => {
                state = State::Checked;
                title(output, POST_OK)?;
            }
            Control::Back | Control::Forward | Control::Reload => {
                if state != State::Released || EXPECTED.get(received) != Some(&command) {
                    return Err(io::Error::other(format!(
                        "unexpected toolbar command at fixture index {received}: {command:?}"
                    )));
                }
                received += 1;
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
                .chain(EXPECTED)
                .chain([Control::Focus(true), Control::Text(POST_AUDIT)]),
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
        assert_title(&mut wire, PRE_OK);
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
                    assert_title(&mut wire, PRE_OK);
                }
                assert!(wire.is_empty(), "the fixture emitted a premature frame");
            }
        }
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
