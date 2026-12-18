use browser_domain::{BrowserCommand, BrowserError, BrowserState, TabId, WindowId};
use std::rc::Rc;
use std::sync::mpsc::{SyncSender, TrySendError};

/// A render-time offer belongs to one close, even if the same view is restored
/// and then closed again without changing its binding.
#[derive(Clone, Default)]
pub(super) struct RestoreOffer(Rc<()>);

impl RestoreOffer {
    pub(super) fn permits(
        &self,
        current: Option<&Self>,
        eligible: bool,
        exact_route: bool,
    ) -> bool {
        eligible && exact_route && current.is_some_and(|other| Rc::ptr_eq(&self.0, &other.0))
    }
}

pub(super) fn can_offer_restore(
    state: &BrowserState,
    window: WindowId,
    tab: TabId,
    closed: bool,
    owned_view: bool,
) -> bool {
    closed
        && owned_view
        && state
            .window(window)
            .is_some_and(|state| state.recently_closed().contains(&tab))
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum RestoreError {
    Model(BrowserError),
    ViewUnavailable,
    ViewBusy,
}

pub(super) const TAB_CLOSED_STATUS: &str = "Вкладка закрыта";
const VIEW_UNAVAILABLE_STATUS: &str = "Нет связи с Servo. Вкладка остаётся закрытой.";
const VIEW_BUSY_STATUS: &str = "Servo занят. Повторите восстановление позже.";
const RESTORE_ERROR_PREFIX: &str = "Не удалось восстановить вкладку: ";

/// Queue acceptance retires old close/restore feedback but adds no banner.
/// Actual engine status remains until the engine or another action changes it.
pub(super) fn restore_status(status: &mut String, result: Result<(), RestoreError>) {
    match result {
        Ok(()) => {
            if matches!(
                status.as_str(),
                TAB_CLOSED_STATUS | VIEW_UNAVAILABLE_STATUS | VIEW_BUSY_STATUS
            ) || status.starts_with(RESTORE_ERROR_PREFIX)
            {
                status.clear();
            }
        }
        Err(RestoreError::ViewUnavailable) => *status = VIEW_UNAVAILABLE_STATUS.into(),
        Err(RestoreError::ViewBusy) => *status = VIEW_BUSY_STATUS.into(),
        Err(RestoreError::Model(error)) => *status = format!("{RESTORE_ERROR_PREFIX}{error:?}"),
    }
}

/// Restore the metadata only after the retained view's queue accepts Show.
/// Queue acceptance does not confirm that the engine has displayed the view.
pub(super) fn restore_retained_tab<C>(
    state: &mut BrowserState,
    window_id: WindowId,
    tab_id: TabId,
    show: Option<(&SyncSender<C>, C)>,
) -> Result<(), RestoreError> {
    let (sender, show) = show.ok_or(RestoreError::ViewUnavailable)?;
    let mut next = state.clone();
    next.dispatch(BrowserCommand::RestoreClosedTab { window_id, tab_id })
        .map_err(RestoreError::Model)?;
    sender.try_send(show).map_err(|error| match error {
        TrySendError::Full(_) => RestoreError::ViewBusy,
        TrySendError::Disconnected(_) => RestoreError::ViewUnavailable,
    })?;
    *state = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        RestoreError, RestoreOffer, can_offer_restore, restore_retained_tab, restore_status,
    };
    use browser_domain::{
        BrowserCommand::{CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow},
        BrowserError, BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    };
    use std::sync::mpsc::{TryRecvError, sync_channel};

    fn closed_tab() -> (BrowserState, WindowId, TabId) {
        let mut state = BrowserState::default();
        let profile_id = ProfileId::new(1).unwrap();
        let workspace_id = WorkspaceId::new(1).unwrap();
        let window_id = WindowId::new(1).unwrap();
        let tab_id = TabId::new(1).unwrap();
        for command in [
            CreateProfile {
                id: profile_id,
                name: "Default".into(),
            },
            CreateWorkspace {
                id: workspace_id,
                profile_id,
                name: "Work".into(),
            },
            OpenWindow {
                id: window_id,
                profile_id,
                workspace_id,
            },
            OpenTab {
                id: tab_id,
                window_id,
            },
            CloseTab { window_id, tab_id },
        ] {
            state.dispatch(command).unwrap();
        }
        (state, window_id, tab_id)
    }

    #[test]
    fn restore_action_requires_the_recent_close_and_an_owned_view() {
        let (mut state, window, tab) = closed_tab();
        assert!(can_offer_restore(&state, window, tab, true, true));
        assert!(!can_offer_restore(&state, window, tab, false, true));
        assert!(!can_offer_restore(&state, window, tab, true, false));
        assert!(!can_offer_restore(
            &state,
            WindowId::new(2).unwrap(),
            tab,
            true,
            true
        ));
        assert!(!can_offer_restore(
            &state,
            window,
            TabId::new(2).unwrap(),
            true,
            true
        ));
        let (tx, rx) = sync_channel(1);
        restore_retained_tab(&mut state, window, tab, Some((&tx, "show"))).unwrap();
        assert_eq!(rx.try_recv(), Ok("show"));
        assert!(!can_offer_restore(&state, window, tab, true, true));
    }

    #[test]
    fn a_rendered_restore_offer_never_matches_the_next_close() {
        let first = RestoreOffer::default();
        let rendered = first.clone();
        assert!(rendered.permits(Some(&first), true, true));
        assert!(!rendered.permits(Some(&first), false, true));
        assert!(!rendered.permits(Some(&first), true, false));
        assert!(!rendered.permits(None, true, true));
        let same_tab_closed_again = RestoreOffer::default();
        assert!(!rendered.permits(Some(&same_tab_closed_again), true, true));
        assert!(same_tab_closed_again.permits(Some(&same_tab_closed_again), true, true));
    }

    #[test]
    fn unavailable_or_disconnected_view_keeps_closed_state() {
        let (mut state, window_id, tab_id) = closed_tab();
        let closed = state.clone();
        let (sender, receiver) = sync_channel(1);
        drop(receiver);
        for show in [None, Some((&sender, ()))] {
            assert_eq!(
                restore_retained_tab(&mut state, window_id, tab_id, show),
                Err(RestoreError::ViewUnavailable)
            );
            assert_eq!(state, closed);
        }
    }

    #[test]
    fn full_queue_keeps_closed_history_and_allows_an_explicit_retry() {
        let (mut state, window_id, tab_id) = closed_tab();
        let (sender, receiver) = sync_channel(1);
        let closed = state.clone();
        sender.try_send("pending").unwrap();
        assert_eq!(
            restore_retained_tab(&mut state, window_id, tab_id, Some((&sender, "show"))),
            Err(RestoreError::ViewBusy)
        );
        assert_eq!(state, closed);
        assert_eq!(receiver.try_recv(), Ok("pending"));
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));

        restore_retained_tab(&mut state, window_id, tab_id, Some((&sender, "show"))).unwrap();
        assert_eq!(receiver.try_recv(), Ok("show"));
        let window = state.window(window_id).unwrap();
        assert_eq!(window.active_tab(), Some(tab_id));
        assert!(window.recently_closed().is_empty());
    }

    #[test]
    fn accepting_restore_clears_only_old_close_or_restore_feedback() {
        for text in [
            "Вкладка закрыта",
            "Нет связи с Servo. Вкладка остаётся закрытой.",
            "Servo занят. Повторите восстановление позже.",
            "Не удалось восстановить вкладку: TabNotRecentlyClosed",
        ] {
            let mut status = text.to_owned();
            restore_status(&mut status, Ok(()));
            assert!(status.is_empty());
        }
        for text in [
            "",
            "Загрузка страницы…",
            "Ошибка Servo: test",
            "Нет связи с Servo",
        ] {
            let mut status = text.to_owned();
            restore_status(&mut status, Ok(()));
            assert_eq!(status, text);
        }
    }

    #[test]
    fn failed_restore_preserves_its_previous_user_messages() {
        let cases = [
            (
                RestoreError::ViewUnavailable,
                "Нет связи с Servo. Вкладка остаётся закрытой.",
            ),
            (
                RestoreError::ViewBusy,
                "Servo занят. Повторите восстановление позже.",
            ),
            (
                RestoreError::Model(BrowserError::TabNotRecentlyClosed),
                "Не удалось восстановить вкладку: TabNotRecentlyClosed",
            ),
        ];
        for (error, expected) in cases {
            let mut status = "Вкладка закрыта".to_owned();
            restore_status(&mut status, Err(error));
            assert_eq!(status, expected);
        }
    }

    #[test]
    fn invalid_restore_never_enqueues_show() {
        let (mut state, window_id, _) = closed_tab();
        let closed = state.clone();
        let (sender, receiver) = sync_channel(1);
        let missing = TabId::new(2).unwrap();
        assert_eq!(
            restore_retained_tab(&mut state, window_id, missing, Some((&sender, ()))),
            Err(RestoreError::Model(BrowserError::TabNotRecentlyClosed))
        );
        assert_eq!(state, closed);
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    }
}
