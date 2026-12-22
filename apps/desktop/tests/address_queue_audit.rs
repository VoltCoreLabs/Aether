#[path = "../examples/toolbar_smoke/address_queue_audit.rs"]
mod audit;

use audit::inspect;
use render_bridge::control::Control;
use std::sync::mpsc::sync_channel;

type Size = (u32, u32, u32);
const BEFORE: Size = (824, 412, 1_f32.to_bits());
const AFTER: Size = (824, 388, 1_f32.to_bits());

fn observe(
    before: Size,
    after: Size,
    may_shrink: bool,
    commands: &[Control],
) -> Result<Option<Control>, &'static str> {
    let (send, receive) = sync_channel(4);
    for command in commands {
        send.try_send(command.clone()).unwrap();
    }
    inspect(before, after, may_shrink, &receive)
}

#[test]
fn empty_connected_fifo_or_exact_one_layout_resize() {
    assert_eq!(observe(BEFORE, BEFORE, false, &[]), Ok(None));
    assert_eq!(observe(BEFORE, BEFORE, true, &[]), Ok(None));
    let resize = Control::Resize(824, 388, 1.);
    assert_eq!(
        observe(BEFORE, AFTER, true, std::slice::from_ref(&resize)),
        Ok(Some(resize))
    );
}

#[test]
fn rejects_navigation_wrong_geometry_extra_commands_and_a_disconnected_proxy() {
    let resize = Control::Resize(824, 388, 1.);
    for unexpected in [
        Control::Navigate("https://example.invalid/".into()),
        Control::Focus(true),
        Control::Text('a'),
        Control::Resize(824, 400, 1.),
        Control::Resize(824, 388, 2.),
    ] {
        assert!(observe(BEFORE, AFTER, true, std::slice::from_ref(&unexpected)).is_err());
        assert!(observe(BEFORE, AFTER, true, &[resize.clone(), unexpected]).is_err());
    }
    assert!(observe(BEFORE, AFTER, true, &[]).is_err());
    assert!(observe(BEFORE, BEFORE, true, std::slice::from_ref(&resize)).is_err());
    assert!(observe(BEFORE, AFTER, false, std::slice::from_ref(&resize)).is_err());
    assert!(observe(AFTER, BEFORE, true, &[Control::Resize(824, 412, 1.)]).is_err());
    let (send, receive) = sync_channel(1);
    drop(send);
    assert!(inspect(BEFORE, BEFORE, true, &receive).is_err());
}
