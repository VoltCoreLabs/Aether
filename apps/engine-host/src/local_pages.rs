//! Built-in, trusted local documents. Request paths select a document but are
//! never interpolated into its contents.

use std::io::{self, Write};

const ICON: &[u8] = include_bytes!("../../desktop/data/icons/hicolor/128x128/apps/Aether.png");
const STYLE: &str = include_str!("pages/local.css");
const GRAPHITE: &str = include_str!("pages/graphite.css");
const LIGHT_LAVENDER: &str = include_str!("pages/light-lavender.css");
const DARK_LAVENDER: &str = include_str!("pages/dark-lavender.css");

struct Page {
    status: &'static str,
    title: &'static str,
    body: &'static str,
}

impl Page {
    fn html(&self, theme: Option<&str>) -> String {
        // Only built-in documents follow Aether's explicit startup preference.
        // Match the desktop fallback without reflecting arbitrary environment text.
        let (media, palette) = match theme {
            Some("dark") => ("all", GRAPHITE),
            Some("light") => ("not all", GRAPHITE),
            Some("light-lavender") => ("all", LIGHT_LAVENDER),
            Some("dark-lavender") => ("all", DARK_LAVENDER),
            _ => ("(prefers-color-scheme: dark)", GRAPHITE),
        };
        let Self { title, body, .. } = self;
        format!(
            "<!doctype html><html lang=\"ru\"><head><meta charset=\"utf-8\">\
             <link rel=\"icon\" type=\"image/png\" sizes=\"128x128\" href=\"/aether-icon.png\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>{title}</title><style>{STYLE}</style>\
             <style media=\"{media}\">{palette}</style></head><body>{body}</body></html>"
        )
    }
}

pub(crate) fn respond(out: &mut impl Write, path: &str, theme: Option<&str>) -> io::Result<()> {
    // Serve one compiled asset only. Request paths never reach the filesystem.
    let html;
    let (status, content_type, body) = if path == "/aether-icon.png" {
        ("200 OK", "image/png", ICON)
    } else {
        let page = page_for(path);
        html = page.html(theme);
        (page.status, "text/html; charset=utf-8", html.as_bytes())
    };
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    out.write_all(body)
}

fn page_for(path: &str) -> Page {
    match path {
        "/" => Page {
            status: "200 OK",
            title: "Aether",
            body: include_str!("pages/start.html"),
        },
        "/about" => Page {
            status: "200 OK",
            title: "О проекте — Aether",
            body: include_str!("pages/about.html"),
        },
        _ => Page {
            status: "404 Not Found",
            title: "Страница не найдена",
            body: include_str!("pages/not_found.html"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_pages_have_their_own_title_language_and_main() {
        for (path, status, title) in [
            ("/", "200 OK", "Aether"),
            ("/about", "200 OK", "О проекте — Aether"),
            ("/missing", "404 Not Found", "Страница не найдена"),
        ] {
            let page = page_for(path);
            let html = page.html(None);
            assert_eq!(page.status, status);
            assert!(html.contains(&format!("<title>{title}</title>")));
            for required in [
                "<html lang=\"ru\">",
                "name=\"viewport\"",
                r#"<link rel="icon" type="image/png" sizes="128x128" href="/aether-icon.png">"#,
                "<main",
                "prefers-color-scheme: dark",
                ":focus-visible",
            ] {
                assert!(html.contains(required), "missing {required} for {path}");
            }
        }
    }

    #[test]
    fn only_known_preferences_steer_the_graphite_palette() {
        let start = page_for("/");
        for (theme, expected) in [
            (Some("dark"), "all"),
            (Some("light"), "not all"),
            (Some("system"), "(prefers-color-scheme: dark)"),
            (
                Some("unexpected-theme-value"),
                "(prefers-color-scheme: dark)",
            ),
            (None, "(prefers-color-scheme: dark)"),
        ] {
            let html = start.html(theme);
            assert!(html.contains(&format!(r#"<style media="{expected}">"#)));
            assert!(!html.contains("unexpected-theme-value"));
        }
    }

    #[test]
    fn lavender_overrides_are_explicit_and_cover_every_built_in_page() {
        for path in ["/", "/about", "/missing"] {
            let page = page_for(path);
            for (name, scheme, canvas) in [
                ("light-lavender", "light", "#f1edf9"),
                ("dark-lavender", "dark", "#1d1a24"),
            ] {
                let html = page.html(Some(name));
                let (_, active) = html.split_once(r#"<style media="all">"#).unwrap();
                assert!(active.contains(&format!("color-scheme: {scheme};")));
                assert!(active.contains(&format!("--canvas: {canvas};")));
                assert!(!html.contains(name));
            }
            assert_eq!(page.html(Some("dark-lavender?")), page.html(None));
        }
    }

    #[test]
    fn only_the_embedded_icon_has_an_image_response() {
        let start = page_for("/").html(None);
        assert!(start.contains(r#"src="/aether-icon.png""#));
        let mut response = Vec::new();
        respond(&mut response, "/aether-icon.png", None).unwrap();
        let boundary = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let headers = std::str::from_utf8(&response[..boundary]).unwrap();
        let body = &response[boundary..];
        assert!(headers.starts_with("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n"));
        assert!(headers.contains(&format!("Content-Length: {}\r\n", body.len())));
        assert!(body.starts_with(b"\x89PNG\r\n\x1a\n"));
        response.clear();
        respond(&mut response, "/other.png", None).unwrap();
        assert!(response.starts_with(b"HTTP/1.1 404 Not Found\r\nContent-Type: text/html"));
    }

    #[test]
    fn navigation_is_local_and_unknown_paths_are_not_reflected() {
        let start = page_for("/").html(None);
        assert!(start.contains("href=\"/about\""));
        let about = page_for("/about").html(None);
        assert!(about.contains("href=\"/\""));
        let missing = page_for("/missing-abcdef").html(None);
        assert!(missing.contains("href=\"/\""));
        assert!(!missing.contains("missing-abcdef"));
        for html in [start, about, missing] {
            assert!(!html.contains("https://"));
            assert!(!html.contains("<script"));
        }
    }
}
