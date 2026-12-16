//! Built-in, trusted local documents. Request paths select a document but are
//! never interpolated into its contents.

use std::borrow::Cow;
use std::io::{self, Write};

const ICON: &[u8] = include_bytes!("../../desktop/data/icons/hicolor/128x128/apps/Aether.png");
const STYLE: &str = include_str!("pages/local.css");
const GRAPHITE: &str = include_str!("pages/graphite.css");
const LIGHT_LAVENDER: &str = include_str!("pages/light-lavender.css");
const DARK_LAVENDER: &str = include_str!("pages/dark-lavender.css");

// The embedded theme styles are inline; only the packaged icon is fetched.
const HTML_CSP_HEADER: &str = concat!(
    "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; ",
    "base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n"
);

struct Page {
    status: &'static str,
    title: &'static str,
    body: Cow<'static, str>,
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
    let (status, content_type, policy, body) = if path == "/aether-icon.png" {
        ("200 OK", "image/png", "", ICON)
    } else {
        let page = page_for(path);
        html = page.html(theme);
        (
            page.status,
            "text/html; charset=utf-8",
            HTML_CSP_HEADER,
            html.as_bytes(),
        )
    };
    write!(
        out,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{policy}Connection: close\r\n\r\n",
        body.len()
    )?;
    out.write_all(body)
}

// Only expose the exact numeric pin of engine-servo's direct dependency.
// A different dependency declaration needs a new, verified source first.
fn servo_pin(manifest: &str) -> Option<&str> {
    let version = manifest
        .lines()
        .skip_while(|line| *line != "[dependencies]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix("servo = \"=")?.strip_suffix('"'))?;
    let mut parts = version.split('.');
    (parts.clone().count() == 3
        && parts.all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())))
    .then_some(version)
}

fn page_for(path: &str) -> Page {
    match path {
        "/" => Page {
            status: "200 OK",
            title: "Aether",
            body: include_str!("pages/start.html").into(),
        },
        "/about" => Page {
            status: "200 OK",
            title: "О проекте — Aether",
            body: format!(
                include_str!("pages/about.html"),
                host = env!("CARGO_PKG_VERSION"),
                servo = servo_pin(include_str!("../crates/engine-servo/Cargo.toml"))
                    .map(|version| format!("<p>Servo: <strong>{version}</strong></p>"))
                    .unwrap_or_default(),
            )
            .into(),
        },
        _ => Page {
            status: "404 Not Found",
            title: "Страница не найдена",
            body: include_str!("pages/not_found.html").into(),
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
    fn built_in_html_has_fixed_content_security_policy() {
        let expected = concat!(
            "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; ",
            "base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        );
        for (path, status) in [
            ("/", "200 OK"),
            ("/about", "200 OK"),
            ("/missing", "404 Not Found"),
        ] {
            let theme = Some("dark-lavender");
            let mut response = Vec::new();
            respond(&mut response, path, theme).unwrap();
            let response = std::str::from_utf8(&response).unwrap();
            let (headers, body) = response.split_once("\r\n\r\n").unwrap();
            assert!(headers.starts_with(&format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n"
            )));
            let policies: Vec<_> = headers
                .lines()
                .filter_map(|line| line.strip_prefix("Content-Security-Policy: "))
                .collect();
            assert_eq!(policies, [expected], "{path}");
            assert!(headers.contains(&format!("Content-Length: {}\r\n", body.len())));
            assert_eq!(body, page_for(path).html(theme));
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
        assert_eq!(
            headers,
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
        );
        assert_eq!(body, ICON);
        response.clear();
        respond(&mut response, "/other.png", None).unwrap();
        assert!(response.starts_with(b"HTTP/1.1 404 Not Found\r\nContent-Type: text/html"));
    }

    #[test]
    fn only_a_direct_exact_numeric_pin_can_enter_the_document() {
        for pin in ["1.2.3", "^1", "=1.2", "=1..3", "=1.2.3<em>"] {
            let manifest = format!("[dependencies]\nservo = \"{pin}\"");
            assert_eq!(servo_pin(&manifest), None);
        }
        let dev_only = "[dependencies]\n[dev-dependencies]\nservo = \"=1.2.3\"";
        assert_eq!(servo_pin(dev_only), None);
    }

    #[test]
    fn only_about_reports_the_host_build_and_locked_servo() {
        let host = format!(">{}</strong>", env!("CARGO_PKG_VERSION"));
        let mut locked = include_str!("../Cargo.lock")
            .split("[[package]]")
            .filter_map(|package| {
                let mut lines = package.trim().lines();
                if lines.next()? != "name = \"servo\"" {
                    return None;
                }
                lines
                    .next()?
                    .strip_prefix("version = \"")?
                    .strip_suffix('"')
            });
        let servo = format!("Servo: <strong>{}</strong>", locked.next().unwrap());
        assert_eq!(locked.next(), None);

        for path in ["/about", "/", "/about?theme=custom", "/missing"] {
            let mut response = Vec::new();
            respond(&mut response, path, Some("dark")).unwrap();
            let html = std::str::from_utf8(&response).unwrap();
            let about = path == "/about";
            assert_eq!(html.contains("Версия компонента движка:"), about, "{path}");
            assert_eq!(html.contains(&host), about, "{path}");
            assert_eq!(html.contains(&servo), about, "{path}");
            assert!(!html.contains("Версия браузера"));
            assert!(!html.contains("theme=custom"));
        }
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
