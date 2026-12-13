use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub fn respond(mut stream: TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut buf = [0; 8192];
    let mut used = 0;
    while !buf[..used].windows(4).any(|s| s == b"\r\n\r\n") {
        let n = stream.read(&mut buf[used..])?;
        if n == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        used += n;
    }
    let (status, body) = if buf.starts_with(b"GET / HTTP/1.") {
        (
            "200 OK",
            include_str!("../../../../tests/fixtures/webview.html"),
        )
    } else {
        ("404 Not Found", "")
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}
