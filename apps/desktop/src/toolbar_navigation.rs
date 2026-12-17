//! Native toolbar command availability, independent of drawing and input dispatch.

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Back,
    Forward,
    Reload,
    Close,
    Restore,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum NavigationState {
    Closed,
    Disconnected,
    AwaitingFrame,
    Ready,
}

impl NavigationState {
    /// This confirms a local input route, not a successful navigation.
    pub(super) const fn from_view(closed: bool, connected: bool, has_frame: bool) -> Self {
        match (closed, connected, has_frame) {
            (true, _, _) => Self::Closed,
            (false, false, _) => Self::Disconnected,
            (false, true, false) => Self::AwaitingFrame,
            (false, true, true) => Self::Ready,
        }
    }
}

impl Action {
    pub(super) fn unavailable(
        self,
        state: NavigationState,
        history_allows: bool,
    ) -> Option<&'static str> {
        use NavigationState::{AwaitingFrame, Closed, Disconnected, Ready};
        match (self, state) {
            (Self::Back, Closed) => Some("Назад: вкладка закрыта"),
            (Self::Forward, Closed) => Some("Вперёд: вкладка закрыта"),
            (Self::Reload, Closed) => Some("Обновить страницу нельзя: вкладка закрыта"),
            (Self::Back, Disconnected) => Some("Назад недоступно: нет связи с Servo"),
            (Self::Forward, Disconnected) => Some("Вперёд недоступно: нет связи с Servo"),
            (Self::Reload, Disconnected) => Some("Обновить страницу нельзя: нет связи с Servo"),
            (Self::Back, AwaitingFrame) => Some("Назад недоступно: страница ещё не отображается"),
            (Self::Forward, AwaitingFrame) => {
                Some("Вперёд недоступно: страница ещё не отображается")
            }
            (Self::Reload, AwaitingFrame) => {
                Some("Обновить страницу нельзя: страница ещё не отображается")
            }
            (Self::Back, Ready) if !history_allows => Some("Назад: нет предыдущей страницы"),
            (Self::Forward, Ready) if !history_allows => Some("Вперёд: нет следующей страницы"),
            (Self::Close | Self::Restore, _) | (_, Ready) => None,
        }
    }

    pub(super) fn permits_click<T: Eq>(
        self,
        state: NavigationState,
        history_allows: bool,
        rendered: Option<T>,
        current: Option<T>,
    ) -> bool {
        match self {
            Self::Close | Self::Restore => true,
            _ => {
                current.is_some()
                    && rendered == current
                    && self.unavailable(state, history_allows).is_none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAVIGATION: [Action; 3] = [Action::Back, Action::Forward, Action::Reload];

    #[test]
    fn closed_view_precedes_history_and_retained_frame() {
        let closed = NavigationState::from_view(true, true, true);
        for action in NAVIGATION {
            assert!(
                action
                    .unavailable(closed, false)
                    .unwrap()
                    .contains("вкладка закрыта")
            );
            assert!(
                action
                    .unavailable(closed, true)
                    .unwrap()
                    .contains("вкладка закрыта")
            );
        }
    }

    #[test]
    fn disconnected_view_precedes_history_even_with_a_stale_frame() {
        for has_frame in [false, true] {
            let disconnected = NavigationState::from_view(false, false, has_frame);
            for action in NAVIGATION {
                for history in [false, true] {
                    assert!(
                        action
                            .unavailable(disconnected, history)
                            .is_some_and(|hint| hint.contains("нет связи с Servo"))
                    );
                }
            }
        }
    }

    #[test]
    fn connected_view_waits_for_a_frame_before_evaluating_history() {
        let waiting = NavigationState::from_view(false, true, false);
        for action in NAVIGATION {
            for history in [false, true] {
                assert!(
                    action
                        .unavailable(waiting, history)
                        .is_some_and(|hint| hint.contains("страница ещё не отображается"))
                );
            }
        }
    }

    #[test]
    fn live_view_respects_real_history_but_reload_does_not_depend_on_it() {
        let live = NavigationState::from_view(false, true, true);
        assert!(
            Action::Back
                .unavailable(live, false)
                .unwrap()
                .contains("нет предыдущей")
        );
        assert!(
            Action::Forward
                .unavailable(live, false)
                .unwrap()
                .contains("нет следующей")
        );
        assert!(Action::Reload.unavailable(live, false).is_none());
        for action in NAVIGATION {
            assert!(action.unavailable(live, true).is_none());
        }
    }

    #[test]
    fn old_button_cannot_dispatch_after_route_or_history_changes() {
        let ready = NavigationState::from_view(false, true, true);
        let disconnected = NavigationState::from_view(false, false, true);
        let waiting = NavigationState::from_view(false, true, false);
        let original_binding = Some(1_u8);
        let replacement_binding = Some(2);
        for action in NAVIGATION {
            assert!(action.permits_click(ready, true, original_binding, original_binding));
            assert!(!action.permits_click(ready, true, original_binding, replacement_binding));
            assert!(!action.permits_click(disconnected, true, original_binding, None));
            assert!(!action.permits_click(waiting, true, original_binding, original_binding));
            assert!(!action.permits_click(ready, true, None::<u8>, None));
        }
        assert!(!Action::Back.permits_click(ready, false, original_binding, original_binding));
        assert!(Action::Reload.permits_click(ready, false, original_binding, original_binding));
    }

    #[test]
    fn tab_actions_are_outside_navigation_readiness() {
        for state in [
            NavigationState::Closed,
            NavigationState::Disconnected,
            NavigationState::AwaitingFrame,
            NavigationState::Ready,
        ] {
            for action in [Action::Close, Action::Restore] {
                assert!(action.unavailable(state, false).is_none());
                assert!(action.permits_click(state, false, None::<u8>, None));
            }
        }
    }
}
