use browser_domain::{
    BrowserCommand::{
        CloseTab, CreatePrivateProfile, CreateProfile, CreateWorkspace, OpenTab, OpenWindow,
    },
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{
        Navigation, Registry, ViewId,
        controlled_get::{GetError, GetSlot, GetTask, ResponseKind},
    },
};
use std::net::SocketAddr;
use url::Url;

fn target() -> Url {
    Url::parse("https://Bücher.example:443/a?fixture=one").unwrap()
}
fn addr() -> SocketAddr {
    "8.8.8.8:443".parse().unwrap()
} // numeric input only, never contacted
fn setup(private: bool) -> (BrowserState, Registry, Navigation) {
    let (p, w, s, t) = (
        ProfileId::new(1).unwrap(),
        WindowId::new(1).unwrap(),
        WorkspaceId::new(1).unwrap(),
        TabId::new(1).unwrap(),
    );
    let mut state = BrowserState::default();
    let name = "Fixture".into();
    for op in [
        if private {
            CreatePrivateProfile { id: p, name }
        } else {
            CreateProfile { id: p, name }
        },
        CreateWorkspace {
            id: s,
            profile_id: p,
            name: "Space".into(),
        },
        OpenWindow {
            id: w,
            profile_id: p,
            workspace_id: s,
        },
        OpenTab {
            id: t,
            window_id: w,
        },
    ] {
        state.dispatch(op).unwrap();
    }
    let mut r = Registry::default();
    let b = r.bind(&state, w, t, ViewId::new(1).unwrap()).unwrap();
    let nav = r.navigate(b).unwrap();
    (state, r, nav)
}
fn issue(
    slot: &mut GetSlot,
    state: &BrowserState,
    r: &Registry,
    n: Navigation,
    url: Url,
    peer: SocketAddr,
) -> Result<GetTask, GetError> {
    let scope = r.scope_approved_https_origin(state, n, &target()).unwrap();
    slot.issue(r, state, n, scope, url, peer)
}
fn result(task: GetTask, text: &[u8]) -> browser_domain::registry::controlled_get::GetReceipt {
    let partial = task
        .start_response(200, ResponseKind::PlainUtf8, text.len())
        .unwrap();
    let (a, b) = text.split_at(text.len() / 2);
    partial
        .append(a)
        .unwrap()
        .append(b)
        .unwrap()
        .finish()
        .unwrap()
}
#[test]
fn only_the_owner_of_a_complete_worker_result_can_accept_it_once() {
    let (state, r, n) = setup(false);
    let mut own = GetSlot::default();
    let mut other = GetSlot::default();
    let task = issue(&mut own, &state, &r, n, target(), addr()).unwrap();
    assert_eq!(
        task.url().as_str(),
        "https://xn--bcher-kva.example/a?fixture=one"
    );
    assert_eq!(task.endpoint(), addr());
    assert_eq!(
        issue(&mut own, &state, &r, n, target(), addr()).err(),
        Some(GetError::Busy)
    );
    let wrong = issue(&mut other, &state, &r, n, target(), addr()).unwrap();
    assert_eq!(
        own.accept(&r, &state, result(wrong, b"foreign")).err(),
        Some(GetError::Unrelated)
    );
    let receipt = std::thread::spawn(move || result(task, "Привет".as_bytes()))
        .join()
        .unwrap();
    let accepted = own.accept(&r, &state, receipt).unwrap();
    assert_eq!(accepted.kind(), ResponseKind::PlainUtf8);
    assert_eq!(accepted.into_bytes(), "Привет".as_bytes());
    assert!(r.is_pending(n), "receiving bytes is not a document commit");
}
#[test]
fn cancel_same_url_new_navigation_restart_and_closed_opening_discard_late_results() {
    let (mut state, mut r, n) = setup(false);
    let mut slot = GetSlot::default();
    let first = issue(&mut slot, &state, &r, n, target(), addr()).unwrap();
    assert!(!first.is_cancelled());
    let late = result(first, b"ready before cancellation");
    slot.cancel();
    let retired = issue(&mut slot, &state, &r, n, target(), addr()).unwrap();
    slot.cancel();
    assert!(retired.is_cancelled());
    assert_eq!(
        retired
            .start_response(200, ResponseKind::PlainUtf8, 1)
            .err(),
        Some(GetError::Cancelled)
    );
    let interrupted = issue(&mut slot, &state, &r, n, target(), addr())
        .unwrap()
        .start_response(200, ResponseKind::PlainUtf8, 2)
        .unwrap()
        .append(b"x")
        .unwrap();
    slot.cancel();
    assert!(interrupted.is_cancelled());
    assert_eq!(interrupted.append(b"y").err(), Some(GetError::Cancelled));
    let next = issue(&mut slot, &state, &r, n, target(), addr()).unwrap();
    assert!(!next.is_cancelled());
    assert_eq!(
        slot.accept(&r, &state, late).err(),
        Some(GetError::Unrelated)
    );
    let n2 = r.navigate(n.binding()).unwrap();
    assert_eq!(
        slot.accept(&r, &state, result(next, b"superseded")).err(),
        Some(GetError::Stale)
    );
    slot.cancel();
    let task = issue(&mut slot, &state, &r, n2, target(), addr()).unwrap();
    let epoch = r.engine_epoch();
    assert!(r.invalidate_engine(epoch).unwrap());
    assert_eq!(
        slot.accept(&r, &state, result(task, b"old engine")).err(),
        Some(GetError::Stale)
    );
    let w = WindowId::new(1).unwrap();
    let t = TabId::new(1).unwrap();
    let b = r.bind(&state, w, t, ViewId::new(1).unwrap()).unwrap();
    let current = r.navigate(b).unwrap();
    slot.cancel();
    let task = issue(&mut slot, &state, &r, current, target(), addr()).unwrap();
    state
        .dispatch(CloseTab {
            window_id: w,
            tab_id: t,
        })
        .unwrap();
    assert_eq!(
        slot.accept(&r, &state, result(task, b"closed")).err(),
        Some(GetError::Stale)
    );
}
#[test]
fn checks_exact_profile_opening_address_port_and_already_approved_origin() {
    let (state, r, n) = setup(false);
    let mut slot = GetSlot::default();
    for (url, peer) in [
        ("https://other.example/a", addr()),
        ("https://Bücher.example/a#fragment", addr()),
        ("https://name@Bücher.example/a", addr()),
        ("https://Bücher.example/a", "127.0.0.1:443".parse().unwrap()),
        ("https://Bücher.example/a", "8.8.8.8:444".parse().unwrap()),
    ] {
        assert!(issue(&mut slot, &state, &r, n, Url::parse(url).unwrap(), peer).is_err());
    }
    let task = issue(&mut slot, &state, &r, n, target(), addr()).unwrap();
    let (other, _, _) = setup(false);
    assert_eq!(
        slot.accept(&r, &other, result(task, b"other model")).err(),
        Some(GetError::Stale)
    );
    let (private, r, n) = setup(true);
    slot.cancel();
    assert_eq!(
        issue(&mut slot, &private, &r, n, target(), addr()).err(),
        Some(GetError::PrivateProfile)
    );
}
#[test]
fn strict_complete_utf8_response_no_partial_or_redirect_output() {
    let (s, r, n) = setup(false);
    let mut holder = GetSlot::default();
    let mut task = || {
        holder.cancel();
        issue(&mut holder, &s, &r, n, target(), addr()).unwrap()
    };
    assert_eq!(
        task().start_response(302, ResponseKind::HtmlUtf8, 1).err(),
        Some(GetError::Response)
    );
    assert_eq!(
        task()
            .start_response(200, ResponseKind::PlainUtf8, 65537)
            .err(),
        Some(GetError::Limit)
    );
    assert_eq!(
        task()
            .start_response(200, ResponseKind::PlainUtf8, 2)
            .unwrap()
            .append(b"x")
            .unwrap()
            .finish()
            .err(),
        Some(GetError::Incomplete)
    );
    assert_eq!(
        task()
            .start_response(200, ResponseKind::PlainUtf8, 1)
            .unwrap()
            .append(b"xx")
            .err(),
        Some(GetError::Limit)
    );
    assert_eq!(
        task()
            .start_response(200, ResponseKind::PlainUtf8, 1)
            .unwrap()
            .append(&[0xff])
            .unwrap()
            .finish()
            .err(),
        Some(GetError::Response)
    );
    let mut slot = GetSlot::default();
    let task = issue(&mut slot, &s, &r, n, target(), addr()).unwrap();
    let receipt = task
        .start_response(200, ResponseKind::HtmlUtf8, 65536)
        .unwrap()
        .append(&vec![b'a'; 65536])
        .unwrap()
        .finish()
        .unwrap();
    let body = slot.accept(&r, &s, receipt).unwrap();
    assert_eq!(body.kind(), ResponseKind::HtmlUtf8);
    assert_eq!(body.into_bytes().len(), 65536);
}
