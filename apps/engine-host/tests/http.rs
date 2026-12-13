use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

#[path = "../examples/support/http.rs"]
mod http;

#[test]
fn serves_only_local_fixture() {
    for (path, status) in [("/", "200 OK"), ("/other", "404 Not Found")] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        write!(client, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
        http::respond(listener.accept().unwrap().0).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.starts_with(&format!("HTTP/1.1 {status}")));
        assert_eq!(response.contains("<form"), path == "/");
    }
}
