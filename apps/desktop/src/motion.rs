//! Apply the system's Reduced Motion preference to native UI animation.

use gpui::App;

fn forced_reduced_motion(
    platform: bool,
    value: Option<&str>,
    system_animations_enabled: impl FnOnce() -> Option<bool>,
) -> bool {
    // Neither an absent OS preference nor the environment can re-enable
    // animations against an existing Reduced Motion decision.
    platform || value == Some("1") || system_animations_enabled() == Some(false)
}

#[cfg(target_os = "windows")]
fn system_animations_enabled() -> Option<bool> {
    use windows::UI::ViewManagement::UISettings;

    // This is a read-only startup sample, not a change subscription.
    UISettings::new()
        .and_then(|settings| settings.AnimationsEnabled())
        .ok()
}

#[cfg(not(target_os = "windows"))]
fn system_animations_enabled() -> Option<bool> {
    // Linux still follows the XDG Settings Portal asynchronously.
    None
}

pub(super) fn initialize(cx: &mut App) {
    let forced = forced_reduced_motion(
        cx.reduce_motion(),
        std::env::var("AETHER_REDUCE_MOTION").ok().as_deref(),
        system_animations_enabled,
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
        let unexpected_read = || panic!("existing Reduced Motion must skip the OS read");
        assert!(forced_reduced_motion(true, None, unexpected_read));
        assert!(forced_reduced_motion(true, Some("0"), unexpected_read));
        assert!(forced_reduced_motion(false, Some("1"), unexpected_read));
    }

    #[test]
    fn only_disabled_system_animations_add_reduce_motion_at_startup() {
        assert!(forced_reduced_motion(false, None, || Some(false)));
        assert!(forced_reduced_motion(false, Some("0"), || Some(false)));
        assert!(!forced_reduced_motion(false, None, || Some(true)));
        assert!(!forced_reduced_motion(false, None, || None));
        assert!(!forced_reduced_motion(false, Some("0"), || None));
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
