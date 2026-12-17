//! One loopback listener per engine-host session, owned until Servo shuts down.
use crate::local_pages;
use std::io::{self, Read};
use std::net::{TcpListener, TcpStream};
use std::num::NonZeroU16;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const IO_TIMEOUT: Duration = Duration::from_millis(250);
const ACCEPT_RECHECK: Duration = Duration::from_millis(25);

pub(super) struct PageServer {
    listener: Arc<TcpListener>,
    stopping: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl PageServer {
    pub(super) fn start(theme: Option<String>) -> io::Result<Self> {
        Self::start_with_handler(move |stream| respond(stream, theme.as_deref()))
    }

    fn start_with_handler(
        handle: impl Fn(TcpStream) -> io::Result<()> + Send + 'static,
    ) -> io::Result<Self> {
        let listener = Arc::new(TcpListener::bind("127.0.0.1:0")?);
        // Keep the address bound until the owned worker has been joined.
        listener.set_nonblocking(true)?;
        let requests = Arc::clone(&listener);
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let worker = thread::Builder::new()
            .name("aether-pages".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    match requests.accept() {
                        Ok(_) if stop.load(Ordering::Acquire) => break,
                        Ok((stream, _)) => {
                            // One disconnected client must not stop subsequent local pages.
                            let _ = handle(stream);
                        }
                        Err(_) => {
                            // Also recheck the flag if no wake arrives. Do not rely on
                            // opening a second socket while trying to close this one.
                            thread::park_timeout(ACCEPT_RECHECK);
                        }
                    }
                }
            })?;
        Ok(Self {
            listener,
            stopping,
            worker: Some(worker),
        })
    }

    pub(super) fn port(&self) -> NonZeroU16 {
        NonZeroU16::new(self.listener.local_addr().expect("bound listener").port())
            .expect("nonzero port")
    }

    pub(super) fn shutdown(mut self) -> io::Result<()> {
        self.stop()
    }

    fn stop(&mut self) -> io::Result<()> {
        self.stop_with_wake(thread::Thread::unpark)
    }

    fn stop_with_wake(&mut self, wake: impl FnOnce(&thread::Thread)) -> io::Result<()> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        self.stopping.store(true, Ordering::Release);
        wake(worker.thread());
        worker
            .join()
            .map_err(|_| io::Error::other("page server thread panicked"))
    }
}

impl Drop for PageServer {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            eprintln!("Could not stop the page server: {error}");
        }
    }
}

fn respond(mut stream: TcpStream, theme: Option<&str>) -> io::Result<()> {
    // The blocking mode of an accepted socket can differ by platform.
    stream.set_nonblocking(false)?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut request = [0; 8192];
    // Multiple reads share the same budget so a fragmented line cannot
    // extend the worker's existing wait on this local client.
    let path = read_request_path(
        &mut request,
        Instant::now() + IO_TIMEOUT,
        |out, remaining| {
            stream.set_read_timeout(Some(remaining))?;
            stream.read(out)
        },
    )?;
    local_pages::respond(&mut stream, path, theme)
}

fn read_request_path(
    request: &mut [u8],
    deadline: Instant,
    mut read: impl FnMut(&mut [u8], Duration) -> io::Result<usize>,
) -> io::Result<&str> {
    let mut used = 0;
    while used < request.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let count = match read(&mut request[used..], remaining) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let end = used + count;
        if let Some(newline) = request[used..end].iter().position(|&byte| byte == b'\n') {
            return Ok(std::str::from_utf8(&request[..used + newline])
                .ok()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("/"));
        }
        used = end;
    }
    Err(io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod request_line_tests {
    use super::*;

    const TEST_BUDGET: Duration = Duration::from_secs(5);

    #[test]
    fn resolves_an_ordinary_request_split_at_each_byte() {
        let request = b"GET /about HTTP/1.1\r\nHost: localhost\r\n\r\n";
        for split in 1..request.len() {
            let mut chunks = [&request[..split], &request[split..]].into_iter();
            let mut buffer = [0; 8192];
            let mut previous = TEST_BUDGET;
            let path = read_request_path(&mut buffer, Instant::now() + TEST_BUDGET, |out, left| {
                assert!(left <= previous);
                previous = left;
                chunks.next().unwrap_or_default().read(out)
            })
            .unwrap();
            assert_eq!(path, "/about", "split at {split}");
        }
    }

    #[test]
    fn completed_routes_keep_the_previous_parser_behavior() {
        for (request, expected) in [
            ("GET / HTTP/1.1\r\n", "/"),
            ("GET /about HTTP/1.1\r\n", "/about"),
            ("GET /aether-icon.png HTTP/1.1\r\n", "/aether-icon.png"),
        ] {
            let mut request = request.as_bytes();
            let mut buffer = [0; 8192];
            let actual = read_request_path(&mut buffer, Instant::now() + TEST_BUDGET, |out, _| {
                request.read(out)
            })
            .unwrap();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn incomplete_line_does_not_choose_a_path() {
        let mut request = &b"GET /ab"[..];
        let mut buffer = [0; 8192];
        let error = read_request_path(&mut buffer, Instant::now() + TEST_BUDGET, |out, _| {
            request.read(out)
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn stops_at_the_existing_capacity_and_at_an_expired_budget() {
        let mut request = &b"GET /about HTTP/1.1\r\n"[..];
        let mut buffer = [0; 12];
        let error = read_request_path(&mut buffer, Instant::now() + TEST_BUDGET, |out, _| {
            request.read(out)
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);

        let error = read_request_path(&mut buffer, Instant::now(), |_, _| {
            panic!("must not read after the shared deadline");
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const LIMIT: Duration = Duration::from_secs(2);

    #[test]
    fn dropping_the_server_releases_its_loopback_listener() {
        let server = PageServer::start(None).unwrap();
        let address = server.listener.local_addr().unwrap();
        assert!(address.ip().is_loopback());
        assert_eq!(address.port(), server.port().get());
        drop(server);
        assert!(TcpStream::connect_timeout(&address, LIMIT).is_err());
    }

    #[test]
    fn stopping_joins_worker_even_without_a_wake() {
        let mut server = PageServer::start(None).unwrap();
        let address = server.listener.local_addr().unwrap();

        // Establish that the worker has served a normal local request before
        // exercising the idle shutdown path with no signal to unpark it.
        let mut socket = TcpStream::connect_timeout(&address, LIMIT).unwrap();
        socket.set_read_timeout(Some(LIMIT)).unwrap();
        socket.set_write_timeout(Some(LIMIT)).unwrap();
        let request = format!("GET /about HTTP/1.1\r\nHost: {address}\r\n\r\n");
        socket.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        drop(socket);

        let (done, stopped) = std::sync::mpsc::sync_channel(1);
        let cleanup = thread::spawn(move || {
            let result = server.stop_with_wake(|_| {});
            drop(server);
            done.send(result).unwrap();
        });
        stopped
            .recv_timeout(LIMIT)
            .expect("idle worker did not stop without a wake")
            .unwrap();
        cleanup.join().unwrap();
        assert!(TcpStream::connect_timeout(&address, LIMIT).is_err());
    }

    #[test]
    fn shutdown_joins_worker_while_client_sends_no_request() {
        use std::sync::mpsc::{TryRecvError, sync_channel};

        let (accepted, ready) = sync_channel(1);
        let server = PageServer::start_with_handler(move |stream| {
            accepted.send(()).unwrap();
            respond(stream, None)
        })
        .unwrap();

        // connect() alone can finish while the connection is still queued.
        let address = server.listener.local_addr().unwrap();
        assert!(address.ip().is_loopback());
        let client = TcpStream::connect_timeout(&address, LIMIT).unwrap();
        ready.recv_timeout(LIMIT).expect("client was not accepted");

        let (done, stopped) = sync_channel(1);
        let cleanup = thread::spawn(move || {
            let _ = done.send(server.shutdown());
        });
        // Keep the peer open until shutdown returns; EOF must not unblock the read.
        stopped
            .recv_timeout(LIMIT)
            .expect("shutdown waited for the idle client")
            .unwrap();
        // The worker owns the only sender for the lifetime of the handler.
        assert_eq!(ready.try_recv(), Err(TryRecvError::Disconnected));
        drop(client);
        cleanup.join().unwrap();
        assert!(TcpStream::connect_timeout(&address, LIMIT).is_err());
    }

    #[test]
    fn local_pages_work_until_orderly_shutdown() {
        let server = PageServer::start(Some("dark".into())).unwrap();
        let address = server.listener.local_addr().unwrap();
        for (path, status, title) in [
            ("/", "200 OK", "Aether"),
            ("/about", "200 OK", "О проекте — Aether"),
            ("/missing", "404 Not Found", "Страница не найдена"),
        ] {
            let mut socket = TcpStream::connect_timeout(&address, LIMIT).unwrap();
            socket.set_read_timeout(Some(LIMIT)).unwrap();
            socket.set_write_timeout(Some(LIMIT)).unwrap();
            let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\n\r\n");
            socket.write_all(request.as_bytes()).unwrap();
            let mut body = String::new();
            socket.read_to_string(&mut body).unwrap();
            assert!(body.starts_with(&format!("HTTP/1.1 {status}\r\n")));
            assert!(body.contains(&format!("<title>{title}</title>")));
            assert!(body.contains(r#"<style media="all">"#));
        }
        server.shutdown().unwrap();
        assert!(TcpStream::connect_timeout(&address, LIMIT).is_err());
    }
}
