//! Presentation of an engine-supplied title in trusted desktop chrome, not in the page.
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

const MAX_SCALARS: usize = 160;
// At most 4 UTF-8 bytes per scalar. Inspect one extra character so the last
// retained grapheme can be distinguished from a cluster crossing the limit.
const LOOKAHEAD_BYTES: usize = (MAX_SCALARS + 1) * 4;

fn separator(c: char) -> bool {
    // All Unicode 17.0 Bidi_Control codepoints (PropList.txt). The separate
    // Join_Control property (ZWNJ/ZWJ) is intentionally not filtered.
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{061c}' |
        '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Keep whole graphemes within the original 160-scalar/640-byte title budget.
/// Return borrowed text for ordinary titles. Never retain a cut combining or
/// joined emoji cluster, even for an unexpectedly large direct caller.
pub fn display_text(raw: &str) -> Cow<'_, str> {
    let mut probe_end = raw.len().min(LOOKAHEAD_BYTES);
    while !raw.is_char_boundary(probe_end) {
        probe_end -= 1;
    }
    let probe = &raw[..probe_end];
    let mut end = 0;
    let mut room = MAX_SCALARS;
    for (offset, cluster) in probe.grapheme_indices(true) {
        let next = offset + cluster.len();
        if next == probe_end && probe_end < raw.len() {
            break;
        }
        let n = cluster.chars().count();
        if n > room {
            break;
        }
        end = next;
        room -= n;
        if room == 0 {
            break;
        }
    }
    let kept = &probe[..end];
    if !kept.chars().any(separator) {
        return Cow::Borrowed(kept.trim());
    }
    let mut clean = String::with_capacity(kept.len());
    let mut chars = kept.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
        }
        clean.push(if separator(c) { ' ' } else { c });
    }
    Cow::Owned(clean.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_chrome_newlines_and_direction_controls_without_affecting_joiners() {
        for c in [
            '\u{061c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
            '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{2028}', '\u{2029}',
            '\0', '\u{0085}',
        ] {
            let input = format!("Один{c}Два");
            assert_eq!(display_text(&input), "Один Два");
        }
        assert_eq!(display_text(" \r\nА\r\nБ\t "), "А Б");
        assert_eq!(display_text("\u{202e}\n\u{2069}"), "");
        let labels = ["Приве́т", "שָׁלוֹם", "العَرَبِيَّة", "می\u{200c}نویسم", "👩‍🔬 🏳️‍🌈"];
        for label in labels {
            assert!(matches!(display_text(label), Cow::Borrowed(s) if s == label));
        }
    }

    #[test]
    fn cap_before_the_whole_boundary_grapheme_and_with_bounded_utf8() {
        let prefix = "я".repeat(159);
        assert_eq!(display_text(&format!("{prefix}е\u{301}х")), prefix);
        assert_eq!(display_text(&format!("{prefix}👩‍🔬х")), prefix);
        let full = format!("{}👩‍🔬", "я".repeat(157));
        assert_eq!(display_text(&format!("{full}х")), full);
        let wide = "🐈".repeat(160);
        assert_eq!(display_text(&format!("{wide}следом")), wide);
        assert_eq!(wide.len(), 640);
        let giant = format!("Началое{}", "\u{301}".repeat(8192));
        assert_eq!(display_text(&giant), "Начало");
        assert_eq!(display_text(&format!("е{}", "\u{301}".repeat(8192))), "");
    }
}
