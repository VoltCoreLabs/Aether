pub mod control;
use std::io::{self, BufRead, Read};

const PACKET_HEADER_LEN: usize = 5;
const FRAME_DIMENSIONS_LEN: usize = 8;
const FRAME_HEADER_LEN: usize = PACKET_HEADER_LEN + FRAME_DIMENSIONS_LEN;
/// Maximum payload bytes of one AE01 event, excluding the packet header.
pub const MAX_EVENT_BYTES: usize = 4096;
const MAX_FRAME_SIDE: u32 = 4096;
const BYTES_PER_PIXEL: usize = 4;
const MAX_FRAME_PAYLOAD: usize =
    FRAME_DIMENSIONS_LEN + (MAX_FRAME_SIDE as usize).pow(2) * BYTES_PER_PIXEL;

fn frame_pixel_bytes(width: u32, height: u32) -> Option<usize> {
    if !(1..=MAX_FRAME_SIDE).contains(&width) || !(1..=MAX_FRAME_SIDE).contains(&height) {
        return None;
    }
    (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(BYTES_PER_PIXEL)
}

fn packet_header(tag: u8, payload_bytes: usize) -> [u8; PACKET_HEADER_LEN] {
    let mut header = [tag, 0, 0, 0, 0];
    header[1..].copy_from_slice(&(payload_bytes as u32).to_le_bytes());
    header
}

/// Build an AE01 event header. The caller follows it with the event bytes.
pub fn event_header(payload_bytes: usize) -> io::Result<[u8; PACKET_HEADER_LEN]> {
    if payload_bytes > MAX_EVENT_BYTES {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(packet_header(b'E', payload_bytes))
}

/// Validate the frame dimensions and build the AE01 header for its RGBA bytes.
pub fn frame_header(
    width: u32,
    height: u32,
    pixel_bytes: usize,
) -> io::Result<[u8; FRAME_HEADER_LEN]> {
    if frame_pixel_bytes(width, height) != Some(pixel_bytes) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut header = [0; FRAME_HEADER_LEN];
    header[..PACKET_HEADER_LEN]
        .copy_from_slice(&packet_header(b'F', FRAME_DIMENSIONS_LEN + pixel_bytes));
    header[PACKET_HEADER_LEN..PACKET_HEADER_LEN + 4].copy_from_slice(&width.to_le_bytes());
    header[PACKET_HEADER_LEN + 4..].copy_from_slice(&height.to_le_bytes());
    Ok(header)
}
pub enum Packet {
    Frame {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Event(String),
}
pub fn handshake(r: &mut impl BufRead) -> io::Result<()> {
    let mut limited = r.take(8192);
    let mut line = Vec::new();
    while limited.read_until(10, &mut line)? > 0 {
        if line == b"AE01\n" {
            return Ok(());
        }
        line.clear();
    }
    Err(io::ErrorKind::InvalidData.into())
}
pub fn read_packet(r: &mut impl Read) -> io::Result<Packet> {
    let mut header = [0; PACKET_HEADER_LEN];
    r.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header[1..].try_into().unwrap()) as usize;
    match (header[0], len) {
        (b'F', FRAME_DIMENSIONS_LEN..=MAX_FRAME_PAYLOAD) => {
            let mut dimensions = [0; FRAME_DIMENSIONS_LEN];
            r.read_exact(&mut dimensions)?;
            let width = u32::from_le_bytes(dimensions[..4].try_into().unwrap());
            let height = u32::from_le_bytes(dimensions[4..].try_into().unwrap());
            let pixel_bytes = len - FRAME_DIMENSIONS_LEN;
            if frame_pixel_bytes(width, height) != Some(pixel_bytes) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut bytes = vec![0; pixel_bytes];
            r.read_exact(&mut bytes)?;
            for pixel in bytes.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            Ok(Packet::Frame {
                width,
                height,
                rgba: bytes,
            })
        }
        (b'E', 0..=MAX_EVENT_BYTES) => {
            let mut bytes = vec![0; len];
            r.read_exact(&mut bytes)?;
            Ok(Packet::Event(String::from_utf8_lossy(&bytes).into_owned()))
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_ordinary_frame_and_event_with_shared_headers() {
        let pixels = [12, 30, 48, 255, 60, 72, 84, 255];
        let event = "Aether ready".as_bytes();
        let mut wire = Vec::new();
        wire.extend_from_slice(&frame_header(2, 1, pixels.len()).unwrap());
        wire.extend_from_slice(&pixels);
        wire.extend_from_slice(&event_header(event.len()).unwrap());
        wire.extend_from_slice(event);

        let mut stream = wire.as_slice();
        let Packet::Frame {
            width,
            height,
            rgba,
        } = read_packet(&mut stream).unwrap()
        else {
            panic!("expected frame");
        };
        assert_eq!((width, height), (2, 1));
        assert_eq!(rgba, [48, 30, 12, 255, 84, 72, 60, 255]);
        let Packet::Event(title) = read_packet(&mut stream).unwrap() else {
            panic!("expected event");
        };
        assert_eq!(title, "Aether ready");
        assert!(stream.is_empty());
    }

    #[test]
    fn rejects_bad_sizes_before_allocation() {
        for data in [b"F\x01\0\0\0", b"E\xff\xff\xff\xff", b"X\0\0\0\0"] {
            assert!(read_packet(&mut &data[..]).is_err());
        }
    }
    #[test]
    fn swaps_red_and_blue() {
        let mut data = vec![b'F'];
        data.extend_from_slice(&24u32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&[12, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
        let Packet::Frame {
            width,
            height,
            rgba: frame,
        } = read_packet(&mut &data[..]).unwrap()
        else {
            panic!()
        };
        assert_eq!((width, height), (2, 2));
        assert_eq!(frame[2], 12);
    }

    #[test]
    fn rejects_frame_dimensions_that_do_not_match_payload() {
        let mut data = vec![b'F'];
        data.extend_from_slice(&8u32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        assert!(read_packet(&mut &data[..]).is_err());
    }
}
pub mod pool;
pub mod split;
