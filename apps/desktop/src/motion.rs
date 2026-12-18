//! Apply the system's Reduced Motion preference to native UI animation.

use gpui::App;

fn forced_reduced_motion(platform: bool, value: Option<&str>) -> bool {
    platform || value == Some("1")
}

#[cfg(not(target_os = "windows"))]
pub(super) fn initialize(cx: &mut App) {
    let explicit = std::env::var("AETHER_REDUCE_MOTION").ok();
    let forced = forced_reduced_motion(cx.reduce_motion(), explicit.as_deref());
    cx.set_reduce_motion(forced);

    // Keep an explicit preference, and do not wait for D-Bus to open a window.
    #[cfg(target_os = "linux")]
    if !forced {
        cx.spawn(watch_portal).detach();
    }
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
pub(crate) enum Lifecycle {
    Registered,
    Quitting,
    Revoked,
    NotObserved,
    Failed,
}

#[cfg(target_os = "windows")]
pub(super) fn initialize(cx: &mut App) {
    initialize_observing(cx, |_| {});
}

#[cfg(target_os = "windows")]
pub(crate) fn initialize_observing(cx: &mut App, observe: impl Fn(Lifecycle) + Clone + 'static) {
    let explicit = std::env::var("AETHER_REDUCE_MOTION").ok();
    let forced = forced_reduced_motion(cx.reduce_motion(), explicit.as_deref());
    winrt::initialize(cx, forced, observe);
}

#[cfg(any(target_os = "windows", test))]
mod changes {
    use async_channel::{Receiver, Sender};

    pub(super) trait Source {
        type Token;
        fn animations_enabled(&self) -> Option<bool>;
        fn subscribe(&self, wake: Sender<()>) -> Option<Self::Token>;
        fn revoke(&self, token: Self::Token) -> bool;
    }

    pub(super) struct Watch<S: Source> {
        source: S,
        wake: Sender<()>,
        token: Option<S::Token>,
    }

    pub(super) fn notify(wake: &Sender<()>) {
        // Full means the GUI already has a reason to re-read the latest value;
        // closed means the app is done. Never block a WinRT callback.
        let _ = wake.try_send(());
    }

    impl<S: Source> Watch<S> {
        pub(super) fn subscribe(source: S) -> (Self, Receiver<()>) {
            let (wake, pending) = async_channel::bounded(1);
            let token = source.subscribe(wake.clone());
            (
                Self {
                    source,
                    wake,
                    token,
                },
                pending,
            )
        }

        pub(super) fn is_live(&self) -> bool {
            self.token.is_some()
        }

        pub(super) fn reduced_motion(&self) -> Option<bool> {
            self.source.animations_enabled().map(|enabled| !enabled)
        }
    }

    impl<S: Source> Drop for Watch<S> {
        fn drop(&mut self) {
            // Close the mailbox before revoking, even if revocation fails or
            // there is a callback already on another thread.
            self.wake.close();
            if let Some(token) = self.token.take() {
                self.source.revoke(token);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{
            cell::{Cell, RefCell},
            rc::Rc,
        };

        #[derive(Default)]
        struct Fixture {
            setting: Cell<Option<bool>>,
            handler: RefCell<Option<Sender<()>>>,
            supported: bool,
            subscriptions: Cell<u8>,
            revocations: Cell<u8>,
        }

        impl Source for Rc<Fixture> {
            type Token = ();
            fn animations_enabled(&self) -> Option<bool> {
                self.setting.get()
            }
            fn subscribe(&self, wake: Sender<()>) -> Option<Self::Token> {
                assert!(self.subscriptions.replace(1) == 0);
                self.supported.then(|| {
                    assert!(self.handler.replace(Some(wake)).is_none());
                })
            }
            fn revoke(&self, (): Self::Token) -> bool {
                assert!(self.revocations.replace(1) == 0);
                assert!(
                    self.handler
                        .borrow()
                        .as_ref()
                        .is_some_and(Sender::is_closed)
                );
                self.handler.take().is_some()
            }
        }

        #[test]
        fn signals_coalesce_and_re_read_only_the_latest_supported_setting() {
            let source = Rc::new(Fixture {
                supported: true,
                ..Fixture::default()
            });
            source.setting.set(Some(true));
            let (watch, events) = Watch::subscribe(source.clone());
            assert!(watch.is_live());
            assert_eq!(watch.reduced_motion(), Some(false));
            let callback = source.handler.borrow().as_ref().unwrap().clone();
            // The first callback does not capture a stale value. One pending
            // signal covers all three changes and the next read observes OFF.
            for setting in [None, Some(true), Some(false)] {
                source.setting.set(setting);
                notify(&callback);
            }
            assert_eq!(events.len(), 1);
            assert_eq!(events.try_recv(), Ok(()));
            assert_eq!(watch.reduced_motion(), Some(true));

            source.setting.set(None);
            notify(&callback);
            assert_eq!(events.try_recv(), Ok(()));
            assert_eq!(watch.reduced_motion(), None);
            source.setting.set(Some(true));
            notify(&callback);
            assert_eq!(events.try_recv(), Ok(()));
            assert_eq!(watch.reduced_motion(), Some(false));

            drop(watch);
            assert_eq!(source.revocations.get(), 1);
            notify(&callback);
            assert_eq!(events.try_recv(), Err(async_channel::TryRecvError::Closed));
        }

        #[test]
        fn unavailable_events_still_allow_a_startup_sample_without_a_token() {
            let source = Rc::new(Fixture::default());
            source.setting.set(Some(false));
            let (watch, events) = Watch::subscribe(source.clone());
            assert!(!watch.is_live());
            assert_eq!(watch.reduced_motion(), Some(true));
            drop(watch);
            assert_eq!(source.revocations.get(), 0);
            assert!(events.is_closed());
        }
    }
}

#[cfg(target_os = "windows")]
mod winrt {
    use super::{
        Lifecycle,
        changes::{self, Source, Watch},
    };
    use gpui::{App, Global};
    use std::{future, rc::Rc};
    use windows::{
        Foundation::TypedEventHandler,
        UI::ViewManagement::{UISettings, UISettingsAnimationsEnabledChangedEventArgs},
    };

    struct Animations<Observe> {
        settings: UISettings,
        observe: Observe,
    }

    impl<Observe: Fn(Lifecycle)> Source for Animations<Observe> {
        type Token = i64;
        fn animations_enabled(&self) -> Option<bool> {
            self.settings.AnimationsEnabled().ok()
        }
        fn subscribe(&self, wake: async_channel::Sender<()>) -> Option<i64> {
            let events =
                TypedEventHandler::<UISettings, UISettingsAnimationsEnabledChangedEventArgs>::new(
                    move |_, _| {
                        changes::notify(&wake);
                        Ok(())
                    },
                );
            match self.settings.AnimationsEnabledChanged(&events) {
                Ok(token) => {
                    (self.observe)(Lifecycle::Registered);
                    Some(token)
                }
                Err(error) => {
                    // Windows before IUISettings6 returns E_NOINTERFACE.
                    // Do not turn other registration failures into proof.
                    const NO_INTERFACE: windows::core::HRESULT =
                        windows::core::HRESULT(0x8000_4002_u32 as i32);
                    (self.observe)(if error.code() == NO_INTERFACE {
                        Lifecycle::NotObserved
                    } else {
                        Lifecycle::Failed
                    });
                    None
                }
            }
        }
        fn revoke(&self, token: i64) -> bool {
            let released = self.settings.RemoveAnimationsEnabledChanged(token).is_ok();
            (self.observe)(if released {
                Lifecycle::Revoked
            } else {
                Lifecycle::Failed
            });
            released
        }
    }

    struct Initialized;
    impl Global for Initialized {}

    pub(super) fn initialize(
        cx: &mut App,
        forced: bool,
        observe: impl Fn(Lifecycle) + Clone + 'static,
    ) {
        if cx.has_global::<Initialized>() {
            return;
        }
        cx.set_global(Initialized);
        if forced {
            cx.set_reduce_motion(true);
            observe(Lifecycle::NotObserved);
            return;
        }

        let Ok(settings) = UISettings::new() else {
            observe(Lifecycle::NotObserved);
            return;
        };
        // Subscribe before sampling so a racing change is not lost. Even
        // without IUISettings6, the older startup getter is still useful.
        let (watch, pending) = Watch::subscribe(Animations {
            settings,
            observe: observe.clone(),
        });
        if let Some(reduced) = watch.reduced_motion() {
            cx.set_reduce_motion(reduced);
        }
        if !watch.is_live() {
            return;
        }

        let subscribed = Rc::new(watch);
        let watch = Rc::downgrade(&subscribed);
        let mut owner = Some(subscribed);
        cx.on_app_quit(move |_| {
            observe(Lifecycle::Quitting);
            drop(owner.take());
            future::ready(())
        })
        .detach();

        // The App owns the observer/token. The task never keeps the observer
        // alive, and only the GUI executor applies model changes.
        cx.spawn(async move |cx| {
            while let Ok(()) = pending.recv().await {
                let Some(owner) = watch.upgrade() else { break };
                if let Some(reduced) = owner.reduced_motion() {
                    cx.update(|app| app.set_reduce_motion(reduced));
                }
            }
        })
        .detach();
    }

    #[cfg(test)]
    #[test]
    fn can_register_and_revoke_the_read_only_event_on_supported_windows() {
        let Ok(settings) = UISettings::new() else {
            eprintln!("WinRT motion event not observed");
            return;
        };
        let source = Animations {
            settings,
            observe: |_| {},
        };
        let (sender, _receiver) = async_channel::bounded(1);
        let Some(token) = source.subscribe(sender) else {
            eprintln!("WinRT motion event not observed");
            return;
        };
        assert!(source.revoke(token));
        eprintln!("WinRT motion event registered and revoked");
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
    fn only_platform_or_explicit_enablement_forces_reduced_motion() {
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
