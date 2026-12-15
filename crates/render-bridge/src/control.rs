#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Control {
    Pointer(u8, f32, f32, f32),
    Text(char),
    Enter,
    Backspace,
    Resize(u32, u32, f32),
    Focus(bool),
    Back,
    Forward,
    Reload,
    Hide,
    Show,
}
impl Control {
    pub fn encode(self) -> [u8; 13] {
        let mut b = [0; 13];
        match self {
            Self::Pointer(tag, x, y, d) => {
                b[0] = tag;
                for (dst, v) in b[1..].as_chunks_mut::<4>().0.iter_mut().zip([x, y, d]) {
                    dst.copy_from_slice(&v.to_le_bytes());
                }
            }
            Self::Text(c) => {
                b[0] = b'T';
                b[1..5].copy_from_slice(&(c as u32).to_le_bytes());
            }
            Self::Enter => b[0] = b'E',
            Self::Backspace => b[0] = b'B',
            Self::Focus(true) => b[0] = b'G',
            Self::Focus(false) => b[0] = b'g',
            Self::Back => b[0] = b'b',
            Self::Forward => b[0] = b'f',
            Self::Reload => b[0] = b'l',
            Self::Hide => b[0] = b'h',
            Self::Show => b[0] = b's',
            Self::Resize(width, height, scale) => {
                b[0] = b'R';
                b[1..5].copy_from_slice(&width.to_le_bytes());
                b[5..9].copy_from_slice(&height.to_le_bytes());
                b[9..13].copy_from_slice(&scale.to_le_bytes());
            }
        }
        b
    }
    pub fn decode(b: [u8; 13]) -> Option<Self> {
        let word = |i: usize| b[i..i + 4].try_into().unwrap();
        match b[0] {
            b'M' | b'D' | b'U' | b'W' => {
                let [x, y, d] = [1, 5, 9].map(|i| f32::from_le_bytes(word(i)));
                ((0.0..4096.).contains(&x) && (0.0..4096.).contains(&y) && d.is_finite())
                    .then_some(Self::Pointer(b[0], x, y, d))
            }
            b'T' => char::from_u32(u32::from_le_bytes(word(1))).map(Self::Text),
            b'R' => {
                let width = u32::from_le_bytes(word(1));
                let height = u32::from_le_bytes(word(5));
                let scale = f32::from_le_bytes(word(9));
                ((1..=4096).contains(&width)
                    && (1..=4096).contains(&height)
                    && (0.5..=4.0).contains(&scale))
                .then_some(Self::Resize(width, height, scale))
            }
            b'E' => Some(Self::Enter),
            b'B' => Some(Self::Backspace),
            b'G' => Some(Self::Focus(true)),
            b'g' => Some(Self::Focus(false)),
            b'b' => Some(Self::Back),
            b'f' => Some(Self::Forward),
            b'l' => Some(Self::Reload),
            b'h' => Some(Self::Hide),
            b's' => Some(Self::Show),
            _ => None,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_and_reject_invalid() {
        let msg = Control::Pointer(b'D', 42., 10., 0.);
        assert_eq!(Control::decode(msg.encode()), Some(msg));
        assert_eq!(Control::decode([255; 13]), None);
        assert_eq!(
            Control::decode(Control::Focus(true).encode()),
            Some(Control::Focus(true))
        );
        assert_eq!(
            Control::decode(Control::Focus(false).encode()),
            Some(Control::Focus(false))
        );
        assert_eq!(
            Control::decode(Control::Pointer(b'M', f32::NAN, 1., 0.).encode()),
            None
        );
        assert_eq!(
            Control::decode(Control::Text('?').encode()),
            Some(Control::Text('?'))
        );
    }

    #[test]
    fn resize_round_trips_and_rejects_out_of_range_values() {
        let resize = Control::Resize(960, 600, 2.0);
        assert_eq!(Control::decode(resize.encode()), Some(resize));
        assert_eq!(Control::decode(Control::Resize(0, 600, 1.0).encode()), None);
        assert_eq!(
            Control::decode(Control::Resize(960, 600, f32::NAN).encode()),
            None
        );
    }

    #[test]
    fn history_controls_round_trip() {
        for control in [
            Control::Back,
            Control::Forward,
            Control::Reload,
            Control::Hide,
            Control::Show,
        ] {
            assert_eq!(Control::decode(control.encode()), Some(control));
        }
    }
}
