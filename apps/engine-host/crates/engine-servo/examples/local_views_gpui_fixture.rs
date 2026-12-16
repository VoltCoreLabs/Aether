//! Test-only local fixture: one Servo, two fixed documents, one active surface.
use browser_engine::BrowserEngine;
use engine_servo::local_views::{LocalViewPair, Slot};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 180;

#[derive(Clone, Copy)]
struct Page {
    slot: Slot,
    command: u8,
    path: &'static str,
    title: &'static str,
    rgb: [u8; 3],
}

const PAGES: [Page; 2] = [
    Page {
        slot: Slot::First,
        command: b'A',
        path: "/",
        title: "Local A",
        rgb: [64, 160, 64],
    },
    Page {
        slot: Slot::Second,
        command: b'B',
        path: "/b",
        title: "Local B",
        rgb: [136, 70, 136],
    },
];

fn next_page(stdin: &mut impl Read) -> io::Result<Option<usize>> {
    let mut command = [0];
    match stdin.read_exact(&mut command) {
        Ok(()) => PAGES
            .iter()
            .position(|page| page.command == command[0])
            .map(Some)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "expected A or B")),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(error),
    }
}

fn serve(mut socket: TcpStream) -> io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    socket.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut line = Vec::new();
    BufReader::new(&socket)
        .take(1024)
        .read_until(b'\n', &mut line)?;
    let mut fields = line.split(|byte| byte.is_ascii_whitespace());
    let (status, body) = match (fields.next(), fields.next()) {
        (Some(b"GET"), Some(path)) => {
            match PAGES.iter().find(|page| page.path.as_bytes() == path) {
                Some(page) => {
                    let [r, g, b] = page.rgb;
                    (
                        "200 OK",
                        format!(
                            "<!doctype html><title>{}</title><style>html,body{{background:rgb({r},{g},{b});margin:0;min-height:100vh}}</style><h1>{}</h1>",
                            page.title, page.title
                        ),
                    )
                }
                None => ("404 Not Found", String::new()),
            }
        }
        _ => ("400 Bad Request", String::new()),
    };
    write!(
        socket,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn selected_frame(
    pair: &mut LocalViewPair,
    listener: &TcpListener,
    page: Page,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let deadline = Instant::now() + Duration::from_secs(8);
    let [r, g, b] = page.rgb;
    let offset = ((WIDTH * (HEIGHT / 2) + WIDTH / 2) * 4) as usize;
    let mut last_pixel = None;
    let mut last_len = 0;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((socket, _)) => serve(socket)?,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error.into()),
        }
        let inactive = pair.tick()?;
        let engine = pair.active();
        for event in inactive.into_iter().chain(engine.events()) {
            if let engine_servo::Event::Error(error) = event {
                return Err(error.into());
            }
        }
        if let Some(frame) = engine.take_frame() {
            last_len = frame.len();
            last_pixel = frame
                .get(offset..offset + 4)
                .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]]);
            if engine.title().as_deref() == Some(page.title)
                && last_len == (WIDTH * HEIGHT * 4) as usize
                && last_pixel == Some([r, g, b, 255])
            {
                if pair.focused(Slot::First) != (page.slot == Slot::First)
                    || pair.focused(Slot::Second) != (page.slot == Slot::Second)
                {
                    return Err("only the chosen local view may have focus".into());
                }
                return Ok(frame);
            }
        }
        engine.wait(Duration::from_millis(16));
    }
    Err(format!(
        "waiting for {}: title={:?}, frame bytes={last_len}, center={last_pixel:?}",
        page.title,
        pair.active().title()
    )
    .into())
}

fn send_frame(output: &mut impl Write, page: Page, frame: &[u8]) -> io::Result<()> {
    let selected = [b'P', b'A', b'I', b'R', b'=', page.command];
    output.write_all(&[b'E'])?;
    output.write_all(&(selected.len() as u32).to_le_bytes())?;
    output.write_all(&selected)?;
    output.write_all(&[b'F'])?;
    output.write_all(&(8 + frame.len() as u32).to_le_bytes())?;
    output.write_all(&WIDTH.to_le_bytes())?;
    output.write_all(&HEIGHT.to_le_bytes())?;
    output.write_all(frame)?;
    output.flush()
}

fn run(pair: &mut LocalViewPair, listener: &TcpListener) -> Result<(), Box<dyn std::error::Error>> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    stdout.write_all(b"AE01\n")?;
    stdout.flush()?;
    let mut visited = [true, false]; // LocalViewPair already opens the first page at /.
    while let Some(index) = next_page(&mut stdin)? {
        let page = PAGES[index];
        pair.select(page.slot)?;
        if !visited[index] {
            let url = format!(
                "http://127.0.0.1:{}{}",
                listener.local_addr()?.port(),
                page.path
            )
            .parse()?;
            if !pair.active().navigate(url) {
                return Err("fixture refused its own local document".into());
            }
            visited[index] = true;
        }
        let frame = selected_frame(pair, listener, page)?;
        send_frame(&mut stdout, page, &frame)?;
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let mut pair = LocalViewPair::open(listener.local_addr()?.port().try_into()?)?;
    let result = run(&mut pair, &listener);
    pair.shutdown();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_b_and_eof_are_accepted() {
        let mut input: &[u8] = b"AB";
        assert_eq!(next_page(&mut input).unwrap(), Some(0));
        assert_eq!(next_page(&mut input).unwrap(), Some(1));
        assert_eq!(next_page(&mut input).unwrap(), None);
        assert_eq!(
            next_page(&mut &b"N"[..]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
