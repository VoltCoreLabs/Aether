//! Address-bar authority for the single, local-only AE01 stream.

use super::{
    AddressQueueError, Binding, Control, Editor, EngineEpoch, StreamRoute, allows_local_navigation,
    confirm_address, enqueue_address,
};
use std::num::NonZeroU16;
use std::sync::mpsc::SyncSender;
use url::Url;

#[derive(Default)]
enum Bootstrap {
    #[default]
    Pending,
    Rejected,
    Ready(Url),
}

/// The first URL record deliberately emitted by the owned stock AE01 host is
/// its loopback server root. Later URL records are page notifications, never
/// a way to acquire or replace that origin.
#[derive(Default)]
pub(super) struct LocalAddress {
    owner: Option<(EngineEpoch, Binding)>,
    start: Bootstrap,
}

impl LocalAddress {
    pub(super) fn connected(route: StreamRoute) -> Self {
        Self {
            owner: Some((route.epoch, route.binding)),
            start: Bootstrap::Pending,
        }
    }

    pub(super) fn origin(&self) -> Option<&Url> {
        match &self.start {
            Bootstrap::Ready(origin) => Some(origin),
            _ => None,
        }
    }

    pub(super) fn report(
        &mut self,
        route: StreamRoute,
        value: &str,
        confirmed: &mut String,
        draft: &mut Editor,
    ) {
        if self.owner != Some((route.epoch, route.binding)) {
            return;
        }
        match &self.start {
            Bootstrap::Pending => {
                if let Some(origin) = bootstrap_origin(value) {
                    // Establish the initial address without eating text the
                    // user may have started typing while Servo was starting.
                    *confirmed = origin.to_string();
                    self.start = Bootstrap::Ready(origin);
                } else {
                    self.start = Bootstrap::Rejected;
                }
            }
            Bootstrap::Ready(origin) => {
                if let Ok(url) = Url::parse(value)
                    && url.as_str() == value
                    && allows_local_navigation(origin, &url)
                {
                    confirm_address(confirmed, draft, &url);
                }
            }
            Bootstrap::Rejected => {}
        }
    }

    /// Enqueue only. The address itself still comes from a URL report.
    pub(super) fn submit(
        &self,
        live: Option<StreamRoute>,
        input: Option<&SyncSender<Control>>,
        target: &Url,
        draft: &mut Editor,
    ) -> Result<(), AddressQueueError> {
        let live = live.ok_or(AddressQueueError::Disconnected)?;
        if self.owner != Some((live.epoch, live.binding)) || input.is_none() {
            return Err(AddressQueueError::Disconnected);
        }
        let Some(origin) = self.origin() else {
            return Err(if matches!(self.start, Bootstrap::Rejected) {
                AddressQueueError::UnconfirmedOrigin
            } else {
                AddressQueueError::AwaitingOrigin
            });
        };
        if !allows_local_navigation(origin, target) {
            return Err(AddressQueueError::Policy);
        }
        enqueue_address(input, target, draft)
    }
}

fn bootstrap_origin(value: &str) -> Option<Url> {
    let literal = value.strip_prefix("http://127.0.0.1:")?.strip_suffix('/')?;
    let port = literal.parse::<NonZeroU16>().ok()?;
    // Accept exactly what the host writes, not arbitrary URL parser aliases.
    if literal != port.to_string() {
        return None;
    }
    Url::parse(value).ok()
}

#[cfg(test)]
mod tests {
    use super::super::StartPage;
    use super::*;
    use browser_domain::{TabId, registry::Registry};
    use std::sync::mpsc::{TryRecvError, sync_channel};

    fn route() -> StreamRoute {
        let tab = TabId::new(1).unwrap();
        let (browser, window) = StartPage::initial_browser(tab);
        StreamRoute::attach(&mut Registry::default(), &browser, window, tab)
    }

    #[test]
    fn only_a_current_owned_bootstrap_can_admit_or_commit_a_local_address() {
        let owned = route();
        let other = route();
        let mut lane = LocalAddress::connected(owned);
        let mut committed = String::new();
        let mut draft = Editor::default();
        let target = Url::parse("http://127.0.0.1:31001/about").unwrap();
        let (sender, receiver) = sync_channel(1);
        let origin = "http://127.0.0.1:31001/";
        draft.insert(&committed, "unfinished");
        for (live, expected) in [
            (None, AddressQueueError::Disconnected),
            (Some(other), AddressQueueError::Disconnected),
            (Some(owned), AddressQueueError::AwaitingOrigin),
        ] {
            assert_eq!(
                lane.submit(live, Some(&sender), &target, &mut draft),
                Err(expected)
            );
            assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
            assert_eq!(draft.value(&committed), "unfinished");
        }
        lane.report(other, origin, &mut committed, &mut draft);
        assert!(committed.is_empty() && lane.origin().is_none());
        lane.report(owned, origin, &mut committed, &mut draft);
        assert_eq!(committed, origin);
        assert_eq!(
            draft.value(&committed),
            "unfinished",
            "bootstrap is not the user's pending navigation"
        );
        draft.select_all();
        draft.insert(&committed, target.as_str());
        let denied = Url::parse("https://example.invalid/?private=synthetic").unwrap();
        assert_eq!(
            lane.submit(Some(owned), Some(&sender), &denied, &mut draft),
            Err(AddressQueueError::Policy)
        );
        assert_eq!(draft.value(&committed), target.as_str());
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
        lane.submit(Some(owned), Some(&sender), &target, &mut draft)
            .unwrap();
        assert_eq!(
            receiver.try_recv().unwrap(),
            Control::Navigate(target.to_string())
        );
        assert_eq!(committed, origin, "queue acceptance is not a commit");
        for (source, report) in [
            (other, target.as_str()),
            (owned, denied.as_str()),
            (owned, "http://127.0.0.1:31002/about"),
            (owned, "http://staff:synthetic@127.0.0.1:31001/about"),
        ] {
            lane.report(source, report, &mut committed, &mut draft);
            assert_eq!(committed, origin);
        }
        lane.report(owned, target.as_str(), &mut committed, &mut draft);
        assert_eq!(committed, target.as_str());
    }

    #[test]
    fn invalid_first_url_never_becomes_authority_and_cannot_be_replaced_by_a_later_event() {
        let current = route();
        let target = Url::parse("http://127.0.0.1:31001/about").unwrap();
        let (sender, receiver) = sync_channel(1);
        for bad in [
            "about:blank",
            "https://example.invalid/?private=synthetic",
            "http://127.0.0.1:0/",
            "http://127.0.0.1:31001/about",
            "http://127.0.0.1:31001/?private=x",
            "http://localhost:31001/",
        ] {
            let mut lane = LocalAddress::connected(current);
            let mut committed = String::new();
            let mut draft = Editor::default();
            draft.insert(&committed, "kept");
            for reported in [bad, "http://127.0.0.1:31001/"] {
                lane.report(current, reported, &mut committed, &mut draft);
                assert!(committed.is_empty() && lane.origin().is_none());
                assert_eq!(draft.value(&committed), "kept");
            }
            assert_eq!(
                lane.submit(Some(current), Some(&sender), &target, &mut draft),
                Err(AddressQueueError::UnconfirmedOrigin)
            );
            assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
        }
    }
}
