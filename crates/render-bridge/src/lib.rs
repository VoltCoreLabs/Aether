pub mod control;
use std::io::{self, BufRead, Read};
pub enum Packet {
    Frame(Vec<u8>),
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
    let mut header = [0; 5];
    r.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header[1..].try_into().unwrap()) as usize;
    match (header[0], len) {
        (b'F', 230400) => {
            let mut bytes = vec![0; len];
            r.read_exact(&mut bytes)?;
            for pixel in bytes.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            Ok(Packet::Frame(bytes))
        }
        (b'E', 0..=4096) => {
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
    fn rejects_bad_sizes_before_allocation() {
        for data in [b"F\x01\0\0\0", b"E\xff\xff\xff\xff", b"X\0\0\0\0"] {
            assert!(read_packet(&mut &data[..]).is_err());
        }
    }
    #[test]
    fn swaps_red_and_blue() {
        let mut data = vec![b'F'];
        data.extend_from_slice(&230400u32.to_le_bytes());
        data.resize(230405, 0);
        data[5] = 12;
        let Packet::Frame(frame) = read_packet(&mut &data[..]).unwrap() else {
            panic!()
        };
        assert_eq!(frame[2], 12);
    }
}
