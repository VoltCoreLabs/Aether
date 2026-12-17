use std::io::{self, Read};

const MAX_NAVIGATION_BYTES: usize = 2048;
pub const MIN_PAGE_ZOOM: u16 = 50;
pub const MAX_PAGE_ZOOM: u16 = 300;
pub const PAGE_SCROLL_KEYS_ARG: &str = "--page-scroll-keys";
pub const PAGE_SCROLL_KEYS_EVENT: &str = "AETHER_PAGE_SCROLL_KEYS=1";

#[derive(Debug, PartialEq, Clone)]
pub enum Control {
    Pointer(u8, f32, f32, f32),
    Text(char),
    Enter,
    Backspace,
    ArrowLeft,
    ArrowRight,
    Delete,
    PageUp,
    PageDown,
    Resize(u32, u32, f32),
    Focus(bool),
    Back,
    Forward,
    Reload,
    PageZoom(u16),
    Navigate(String),
    Hide,
    Show,
}
impl Control {
    /// Check the serialized AE01 navigation payload without allocating a frame.
    /// This is a transport bound, not a policy about which addresses may load.
    pub fn can_encode_navigation(url: &str) -> bool {
        (1..=MAX_NAVIGATION_BYTES).contains(&url.len()) && !url.chars().any(char::is_control)
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        if let Self::Navigate(url) = &self {
            if !Self::can_encode_navigation(url) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let bytes = url.as_bytes();
            let mut frame = Vec::with_capacity(5 + bytes.len());
            frame.push(b'N');
            frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            frame.extend_from_slice(bytes);
            return Ok(frame);
        }
        let mut b = [0; 13];
        match self {
            Self::Pointer(tag, x, y, d) => {
                b[0] = *tag;
                for (dst, v) in b[1..].as_chunks_mut::<4>().0.iter_mut().zip([x, y, d]) {
                    dst.copy_from_slice(&v.to_le_bytes());
                }
            }
            Self::Text(c) => {
                b[0] = b'T';
                b[1..5].copy_from_slice(&(*c as u32).to_le_bytes());
            }
            Self::Enter => b[0] = b'E',
            Self::Backspace => b[0] = b'B',
            Self::ArrowLeft => b[0] = b'<',
            Self::ArrowRight => b[0] = b'>',
            Self::Delete => b[0] = b'X',
            Self::PageUp => b[0] = b'K',
            Self::PageDown => b[0] = b'k',
            Self::Focus(true) => b[0] = b'G',
            Self::Focus(false) => b[0] = b'g',
            Self::Back => b[0] = b'b',
            Self::Forward => b[0] = b'f',
            Self::Reload => b[0] = b'l',
            Self::PageZoom(percent) => {
                if !(MIN_PAGE_ZOOM..=MAX_PAGE_ZOOM).contains(percent) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                b[0] = b'Z';
                b[1..3].copy_from_slice(&percent.to_le_bytes());
            }
            Self::Hide => b[0] = b'h',
            Self::Show => b[0] = b's',
            Self::Resize(width, height, scale) => {
                b[0] = b'R';
                b[1..5].copy_from_slice(&width.to_le_bytes());
                b[5..9].copy_from_slice(&height.to_le_bytes());
                b[9..13].copy_from_slice(&scale.to_le_bytes());
            }
            Self::Navigate(_) => unreachable!(),
        }
        Ok(b.to_vec())
    }

    pub fn read(reader: &mut impl Read) -> io::Result<Option<Self>> {
        let mut tag = [0];
        match reader.read(&mut tag)? {
            0 => return Ok(None),
            1 => {}
            _ => unreachable!(),
        }
        if tag[0] == b'N' {
            let mut length = [0; 4];
            reader.read_exact(&mut length)?;
            let length = u32::from_le_bytes(length) as usize;
            if !(1..=MAX_NAVIGATION_BYTES).contains(&length) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut bytes = vec![0; length];
            reader.read_exact(&mut bytes)?;
            let url = String::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
            if url.chars().any(char::is_control) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            return Ok(Some(Self::Navigate(url)));
        }
        let mut frame = [0; 13];
        frame[0] = tag[0];
        reader.read_exact(&mut frame[1..])?;
        Self::decode(frame)
            .map(Some)
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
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
            b'<' if b[1..] == [0; 12] => Some(Self::ArrowLeft),
            b'>' if b[1..] == [0; 12] => Some(Self::ArrowRight),
            b'X' if b[1..] == [0; 12] => Some(Self::Delete),
            b'K' if b[1..] == [0; 12] => Some(Self::PageUp),
            b'k' if b[1..] == [0; 12] => Some(Self::PageDown),
            b'G' => Some(Self::Focus(true)),
            b'g' => Some(Self::Focus(false)),
            b'b' => Some(Self::Back),
            b'f' => Some(Self::Forward),
            b'l' => Some(Self::Reload),
            b'Z' => {
                let percent = u16::from_le_bytes([b[1], b[2]]);
                ((MIN_PAGE_ZOOM..=MAX_PAGE_ZOOM).contains(&percent)
                    && b[3..].iter().all(|&byte| byte == 0))
                .then_some(Self::PageZoom(percent))
            }
            b'h' => Some(Self::Hide),
            b's' => Some(Self::Show),
            _ => None,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn page_scroll_keys_have_fixed_payload_free_ae01_frames() {
        for (command, tag) in [(Control::PageUp, b'K'), (Control::PageDown, b'k')] {
            let mut wire = [0; 13];
            wire[0] = tag;
            assert_eq!(command.encode().unwrap(), wire);
            assert_eq!(
                Control::read(&mut Cursor::new(wire)).unwrap(),
                Some(command.clone())
            );
            assert!(crate::split::WebInput::new(command).is_err());
            wire[12] = 1;
            assert_eq!(Control::decode(wire), None);
        }
    }

    #[test]
    fn web_edit_keys_have_distinct_fixed_frames_without_payload() {
        for (command, tag) in [
            (Control::ArrowLeft, b'<'),
            (Control::ArrowRight, b'>'),
            (Control::Delete, b'X'),
        ] {
            let mut frame = [0; 13];
            frame[0] = tag;
            assert_eq!(command.encode().unwrap(), frame);
            assert_eq!(
                Control::read(&mut Cursor::new(frame)).unwrap(),
                Some(command)
            );
            frame[12] = 1;
            assert_eq!(Control::decode(frame), None);
        }
    }

    #[test]
    fn round_trip_and_reject_invalid() {
        let msg = Control::Pointer(b'D', 42., 10., 0.);
        assert_eq!(
            Control::decode(msg.encode().unwrap().try_into().unwrap()),
            Some(msg)
        );
        assert_eq!(Control::decode([255; 13]), None);
        assert_eq!(
            Control::decode(Control::Focus(true).encode().unwrap().try_into().unwrap()),
            Some(Control::Focus(true))
        );
        assert_eq!(
            Control::decode(Control::Focus(false).encode().unwrap().try_into().unwrap()),
            Some(Control::Focus(false))
        );
        assert_eq!(
            Control::decode(
                Control::Pointer(b'M', f32::NAN, 1., 0.)
                    .encode()
                    .unwrap()
                    .try_into()
                    .unwrap()
            ),
            None
        );
        assert_eq!(
            Control::decode(Control::Text('?').encode().unwrap().try_into().unwrap()),
            Some(Control::Text('?'))
        );
    }

    #[test]
    fn resize_round_trips_and_rejects_out_of_range_values() {
        let resize = Control::Resize(960, 600, 2.0);
        assert_eq!(
            Control::decode(resize.encode().unwrap().try_into().unwrap()),
            Some(resize)
        );
        assert_eq!(
            Control::decode(
                Control::Resize(0, 600, 1.0)
                    .encode()
                    .unwrap()
                    .try_into()
                    .unwrap()
            ),
            None
        );
        assert_eq!(
            Control::decode(
                Control::Resize(960, 600, f32::NAN)
                    .encode()
                    .unwrap()
                    .try_into()
                    .unwrap()
            ),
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
            assert_eq!(
                Control::decode(control.encode().unwrap().try_into().unwrap()),
                Some(control)
            );
        }
    }

    #[test]
    fn page_zoom_round_trips_and_rejects_out_of_range_percentages() {
        for percent in [50, 100, 150, 300] {
            let cmd = Control::PageZoom(percent);
            let mut reader = Cursor::new(cmd.encode().unwrap());
            assert_eq!(Control::read(&mut reader).unwrap(), Some(cmd));
        }
        for percent in [0_u16, 49, 301, u16::MAX] {
            assert!(Control::PageZoom(percent).encode().is_err());
            let mut frame = [0; 13];
            frame[0] = b'Z';
            frame[1..3].copy_from_slice(&percent.to_le_bytes());
            assert_eq!(Control::decode(frame), None);
        }
    }

    #[test]
    fn navigation_preflight_checks_the_existing_payload_boundaries() {
        let start = "http://127.0.0.1/";
        let boundary = format!("{start}{}", "a".repeat(MAX_NAVIGATION_BYTES - start.len()));
        let longer = format!("{boundary}a");
        assert!(Control::can_encode_navigation(&boundary));
        for rejected in ["", "http://127.0.0.1/\u{0085}", longer.as_str()] {
            assert!(!Control::can_encode_navigation(rejected));
        }

        // A valid boundary operand still survives the unchanged memory codec.
        let control = Control::Navigate(boundary);
        let mut bytes = Cursor::new(control.encode().unwrap());
        assert_eq!(Control::read(&mut bytes).unwrap(), Some(control));
    }

    #[test]
    fn navigation_control_round_trips_with_bounded_utf8_payload() {
        let control = Control::Navigate("http://127.0.0.1:8080/about?q=tea".into());
        let mut bytes = Cursor::new(control.clone().encode().unwrap());
        assert_eq!(Control::read(&mut bytes).unwrap(), Some(control));

        let mut oversized = Cursor::new([b'N', 1, 8, 0, 0]);
        assert_eq!(
            Control::read(&mut oversized).unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
}
