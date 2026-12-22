//! Audit the intercepted FIFO without ever formatting its payload.
use render_bridge::control::Control;
use std::sync::mpsc::{Receiver, TryRecvError};

type Size = (u32, u32, u32);

pub(super) fn inspect(
    before: Size,
    after: Size,
    may_shrink: bool,
    receive: &Receiver<Control>,
) -> Result<Option<Control>, &'static str> {
    let first = receive.try_recv();
    if before == after {
        return match first {
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("proxy disconnected"),
            Ok(_) => Err("unexpected control without a layout change"),
        };
    }
    if !may_shrink
        || before.0 != after.0
        || before.2 != after.2
        || after.1 == 0
        || after.1 >= before.1
    {
        return Err("unexpected viewport change");
    }
    let resize = match first {
        Ok(Control::Resize(w, h, scale)) if (w, h, scale.to_bits()) == after => {
            Control::Resize(w, h, scale)
        }
        _ => return Err("expected only the measured viewport resize"),
    };
    match receive.try_recv() {
        Err(TryRecvError::Empty) => Ok(Some(resize)),
        Err(TryRecvError::Disconnected) => Err("proxy disconnected after resize"),
        Ok(_) => Err("extra control after resize"),
    }
}
