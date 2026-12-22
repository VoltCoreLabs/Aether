//! Only fixed app-owned feedback leaves the AE01 error/status boundary.

enum PageNotice {
    LocalOnly,
    Failed,
}

impl PageNotice {
    fn from_event(event: &str) -> Option<Self> {
        let reason = event.strip_prefix("AETHER_ERROR=")?;
        Some(match reason {
            "Доступны только страницы локального сервера Aether" => {
                Self::LocalOnly
            }
            _ => Self::Failed,
        })
    }

    fn text(self) -> &'static str {
        match self {
            Self::LocalOnly => "Можно открыть только встроенные страницы Aether.",
            Self::Failed => "Не удалось отобразить страницу. Попробуйте обновить её.",
        }
    }
}

/// Servo's scoped load notifications do not prove a navigation commit.
pub(super) fn loading(value: &str) -> Option<bool> {
    match value {
        "Started" | "HeadParsed" => Some(true),
        "Complete" => Some(false),
        _ => None,
    }
}

pub(super) fn apply(event: &str, status: &mut String, loading: &mut bool) {
    // Unknown wire events must not replace the current user-facing status.
    if let Some(notice) = PageNotice::from_event(event) {
        *loading = false;
        status.clear();
        status.push_str(notice.text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_servo_loading_states_change_chrome() {
        assert_eq!(loading("Started"), Some(true));
        assert_eq!(loading("HeadParsed"), Some(true));
        assert_eq!(loading("Complete"), Some(false));
        for unknown in [
            "",
            "AlmostComplete",
            "Started\nsecret",
            "unknown",
            " Complete",
        ] {
            assert_eq!(loading(unknown), None);
        }
    }

    fn deliver(payload: &str, status: &mut String, loading: &mut bool) {
        let mut bytes = render_bridge::event_header(payload.len()).unwrap().to_vec();
        bytes.extend_from_slice(payload.as_bytes());
        let render_bridge::Packet::Event(event) =
            render_bridge::read_packet(&mut &bytes[..]).unwrap()
        else {
            panic!("expected an AE01 event");
        };
        apply(&event, status, loading);
    }

    #[test]
    fn exact_local_denial_is_actionable_without_echoing_other_error_text() {
        for (wire, expected) in [
            (
                "AETHER_ERROR=Доступны только страницы локального сервера Aether",
                "Можно открыть только встроенные страницы Aether.",
            ),
            (
                "AETHER_ERROR=Доступны только страницы локального сервера Aether?private=synthetic",
                "Не удалось отобразить страницу. Попробуйте обновить её.",
            ),
            (
                "AETHER_ERROR=https://example.invalid/?case=synthetic\nprivate",
                "Не удалось отобразить страницу. Попробуйте обновить её.",
            ),
            (
                "AETHER_ERROR=",
                "Не удалось отобразить страницу. Попробуйте обновить её.",
            ),
        ] {
            let mut loading = true;
            let mut status = String::new();
            deliver(wire, &mut status, &mut loading);
            assert!(!loading);
            assert_eq!(status, expected);
        }
    }

    #[test]
    fn unknown_events_leave_existing_feedback_and_load_state_untouched() {
        for wire in [
            "AETHER_FUTURE=https://example.invalid/?case=synthetic",
            "unstructured synthetic data",
            "xAETHER_ERROR=example",
        ] {
            let mut loading = true;
            let mut status = String::from("Нет связи с Servo");
            deliver(wire, &mut status, &mut loading);
            assert!(loading);
            assert_eq!(status, "Нет связи с Servo");
        }
    }
}
