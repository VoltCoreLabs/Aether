//! Keep the application's existing Reduced Motion policy in sync with Linux.

use gpui::App;

fn forced_reduced_motion(platform: bool, value: Option<&str>) -> bool {
    platform || value == Some("1")
}

pub(super) fn initialize(cx: &mut App) {
    let forced = forced_reduced_motion(
        cx.reduce_motion(),
        std::env::var("AETHER_REDUCE_MOTION").ok().as_deref(),
    );
    cx.set_reduce_motion(forced);

    // Keep an explicit preference, and do not wait for D-Bus to open a window.
    #[cfg(target_os = "linux")]
    if !forced {
        cx.spawn(watch_portal).detach();
    }
}

#[cfg(target_os = "linux")]
fn portal_preference(value: Option<u32>) -> Option<bool> {
    match value {
        Some(0) => Some(false),
        Some(1) => Some(true),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
async fn watch_portal(cx: &mut gpui::AsyncApp) {
    use ashpd::desktop::settings::{APPEARANCE_NAMESPACE, REDUCED_MOTION_KEY, Settings};
    use futures_util::StreamExt;

    let Ok(settings) = Settings::new().await else {
        return;
    };
    // Subscribe before reading the initial value so a change during startup
    // cannot be missed. Re-read on notification instead of applying a possibly
    // stale queued value. A failed read or disconnected portal leaves the app's
    // last setting intact.
    let mut changes = settings
        .receive_reduced_motion_changed()
        .await
        .ok()
        .map(Box::pin);
    loop {
        let preference = settings
            .read::<u32>(APPEARANCE_NAMESPACE, REDUCED_MOTION_KEY)
            .await
            .ok();
        if let Some(reduced) = portal_preference(preference) {
            cx.update(|app| app.set_reduce_motion(reduced));
        }
        let Some(changes) = changes.as_mut() else {
            break;
        };
        if changes.next().await.is_none() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_or_platform_reduced_motion_stays_forced() {
        assert!(forced_reduced_motion(true, None));
        assert!(forced_reduced_motion(true, Some("0")));
        assert!(forced_reduced_motion(false, Some("1")));
        assert!(!forced_reduced_motion(false, None));
        assert!(!forced_reduced_motion(false, Some("0")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_successful_portal_read_can_change_the_preference() {
        assert_eq!(portal_preference(Some(1)), Some(true));
        assert_eq!(portal_preference(Some(0)), Some(false));
        assert_eq!(portal_preference(Some(2)), None);
        assert_eq!(portal_preference(None), None);
    }
}
