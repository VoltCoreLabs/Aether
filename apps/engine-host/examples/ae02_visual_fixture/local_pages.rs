//! Only this test binary overrides the fixed loopback start document.
use std::io::{self, Write};

const START: &[u8] = include_bytes!("scroll.html");

pub(crate) fn respond(out: &mut impl Write, path: &str, theme: Option<&str>) -> io::Result<()> {
    if path != "/" {
        return super::stock_pages::respond(out, path, theme);
    }
    write!(
        out,
        concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; ",
            "base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n",
            "Content-Length: {}\r\n",
            "Connection: close\r\n\r\n",
        ),
        START.len()
    )?;
    out.write_all(START)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_owned_root_contains_two_visual_sections_and_a_real_link() {
        let mut response = Vec::new();
        respond(&mut response, "/", None).unwrap();
        let response = String::from_utf8(response).unwrap();
        let (header, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(header.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(header.contains("default-src 'none'; style-src 'unsafe-inline'"));
        assert!(
            header
                .lines()
                .any(|line| line == format!("Content-Length: {}", body.len()))
        );
        assert!(body.contains("id=\"overview\"") && body.contains("id=\"details\""));
        assert!(body.contains("href=\"/about\""));
        assert!(!body.contains("<script"));
    }

    #[test]
    fn the_about_document_and_all_other_responses_use_the_stock_route() {
        for path in ["/about", "/aether-icon.png", "/unknown", "/?next=ignored"] {
            for theme in [None, Some("light"), Some("dark")] {
                let mut actual = Vec::new();
                respond(&mut actual, path, theme).unwrap();
                let mut stock = Vec::new();
                super::super::stock_pages::respond(&mut stock, path, theme).unwrap();
                assert_eq!(actual, stock, "{path}");
            }
        }
    }
}
