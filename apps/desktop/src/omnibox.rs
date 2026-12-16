//! Parse submitted text only. No network requests or remote suggestions.
use url::Url;

#[derive(Debug, PartialEq, Eq)]
pub enum Intent {
    Navigate(Url),
    Search(Query),
}
#[derive(Debug, PartialEq, Eq)]
pub struct Query(String);
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Empty,
    Invalid,
    Unsupported,
}

/// The value shared by the address field, accessibility tree and submission.
/// Only an untouched or cleared draft falls back to the current address.
/// Keep whitespace and invalid drafts intact for validation by `parse`.
pub fn field_value<'a>(current: &'a str, draft: &'a str) -> &'a str {
    if draft.is_empty() { current } else { draft }
}

fn valid_authority(url: &Url) -> bool {
    url.has_host() && url.username().is_empty() && url.password().is_none()
}
impl Query {
    /// Build a URL for a configured HTTPS provider with a single q parameter.
    pub fn url(&self, mut provider: Url) -> Result<Url, Error> {
        if provider.scheme() != "https"
            || !valid_authority(&provider)
            || provider.query_pairs().any(|(key, _)| key == "q")
        {
            return Err(Error::Invalid);
        }
        provider.query_pairs_mut().append_pair("q", &self.0);
        Ok(provider)
    }
}

pub fn parse(input: &str) -> Result<Intent, Error> {
    if input.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    let text = input.trim();
    if text.is_empty() {
        return Err(Error::Empty);
    }
    if text.contains('\\') || text.starts_with(['/', '?', '#']) {
        return Err(Error::Invalid);
    }
    let explicit = text
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || text
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let authority = if explicit {
        text.split_once("://").unwrap().1
    } else {
        text
    }
    .split(['/', '?', '#'])
    .next()
    .unwrap();
    if authority.is_empty() || authority.contains('@') {
        return Err(Error::Invalid);
    }
    let url = if explicit {
        Url::parse(text)
    } else {
        let host = authority.split(':').next().unwrap();
        let looks_like_host = host.contains('.')
            || host.eq_ignore_ascii_case("localhost")
            || authority.starts_with('[');
        if authority.contains(':') && !looks_like_host {
            return Err(Error::Unsupported);
        }
        if !looks_like_host || authority.contains(char::is_whitespace) {
            if text.contains("://")
                || text.contains('@')
                || (!authority.contains(char::is_whitespace) && text.contains('/'))
            {
                return Err(Error::Invalid);
            }
            return Ok(Intent::Search(Query(text.to_owned())));
        }
        Url::parse(&format!("https://{text}"))
    }
    .map_err(|_| Error::Invalid)?;
    if !valid_authority(&url) {
        return Err(Error::Invalid);
    }
    Ok(Intent::Navigate(url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submitting_an_unedited_field_uses_its_visible_url() {
        let current = "http://127.0.0.1:8000/about";
        assert_eq!(
            parse(field_value(current, "")),
            Ok(Intent::Navigate(Url::parse(current).unwrap()))
        );
        assert_eq!(parse(field_value("", "")), Err(Error::Empty));
    }

    #[test]
    fn a_draft_never_silently_submits_the_current_page() {
        let current = "http://127.0.0.1:8000/";
        let other = "http://127.0.0.1:8000/about";
        assert_eq!(field_value(current, other), other);
        assert_eq!(parse(field_value(current, "  ")), Err(Error::Empty));
        assert_eq!(parse(field_value(current, "/")), Err(Error::Invalid));
        assert_eq!(
            parse(field_value(current, "data:text,hello")),
            Err(Error::Unsupported)
        );
        assert!(matches!(
            parse(field_value(current, "чай")),
            Ok(Intent::Search(_))
        ));
    }
}
