#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Control {
    Pointer(u8, f32, f32, f32),
    Text(char),
    Enter,
    Backspace,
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
        }
        b
    }
    pub fn decode(b: [u8; 13]) -> Option<Self> {
        let word = |i: usize| b[i..i + 4].try_into().unwrap();
        match b[0] {
            b'M' | b'D' | b'U' | b'W' => {
                let [x, y, d] = [1, 5, 9].map(|i| f32::from_le_bytes(word(i)));
                ((0.0..320.).contains(&x) && (0.0..180.).contains(&y) && d.is_finite())
                    .then_some(Self::Pointer(b[0], x, y, d))
            }
            b'T' => char::from_u32(u32::from_le_bytes(word(1))).map(Self::Text),
            b'E' => Some(Self::Enter),
            b'B' => Some(Self::Backspace),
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
            Control::decode(Control::Pointer(b'M', f32::NAN, 1., 0.).encode()),
            None
        );
        assert_eq!(
            Control::decode(Control::Text('?').encode()),
            Some(Control::Text('?'))
        );
    }
}
