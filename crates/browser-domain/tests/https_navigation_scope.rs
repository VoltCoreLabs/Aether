use browser_domain::{
    BrowserCommand::{
        CloseTab, CreateProfile, CreateWorkspace, OpenTab, OpenWindow, RestoreClosedTab,
    },
    BrowserState, ProfileId, TabId, WindowId, WorkspaceId,
    registry::{HttpsScopeError, Registry, ViewId},
};
use url::Url;

fn model() -> (BrowserState, WindowId, [TabId; 2]) {
    let mut state = BrowserState::default();
    let profile = ProfileId::new(1).unwrap();
    let workspace = WorkspaceId::new(1).unwrap();
    let window = WindowId::new(1).unwrap();
    let [a, b] = [1, 2].map(|n| TabId::new(n).unwrap());
    for command in [
        CreateProfile {
            id: profile,
            name: "Test".into(),
        },
        CreateWorkspace {
            id: workspace,
            profile_id: profile,
            name: "Space".into(),
        },
        OpenWindow {
            id: window,
            profile_id: profile,
            workspace_id: workspace,
        },
        OpenTab {
            id: a,
            window_id: window,
        },
        OpenTab {
            id: b,
            window_id: window,
        },
    ] {
        state.dispatch(command).unwrap();
    }
    (state, window, [a, b])
}

fn url(input: &str) -> Url {
    Url::parse(input).unwrap()
}
fn initial() -> Url {
    url("https://Bücher.example:443/a?fixture=one#part")
}

#[test]
fn checks_the_approved_origin_not_the_path_or_another_destination() {
    let (state, w, [a, _]) = model();
    let mut registry = Registry::default();
    let binding = registry
        .bind(&state, w, a, ViewId::new(1).unwrap())
        .unwrap();
    let nav = registry.navigate(binding).unwrap();
    let scope = registry
        .scope_approved_https_origin(&state, nav, &initial())
        .unwrap();
    assert_eq!(
        scope.check(
            &registry,
            &state,
            nav,
            &url("https://xn--bcher-kva.example/next?x=2")
        ),
        Ok(())
    );
    for (input, cause) in [
        (
            "https://xn--bcher-kva.example:8443/path",
            HttpsScopeError::OtherOrigin,
        ),
        ("https://other.example/path", HttpsScopeError::OtherOrigin),
        (
            "http://xn--bcher-kva.example/",
            HttpsScopeError::InvalidHttpsTarget,
        ),
        ("file:///fixture", HttpsScopeError::InvalidHttpsTarget),
        (
            "https://fixture@xn--bcher-kva.example/",
            HttpsScopeError::InvalidHttpsTarget,
        ),
    ] {
        assert_eq!(scope.check(&registry, &state, nav, &url(input)), Err(cause));
    }
    assert!(matches!(
        registry.scope_approved_https_origin(&state, nav, &url("http://site.example/")),
        Err(HttpsScopeError::InvalidHttpsTarget)
    ));
    // A trusted owner can bind an independently approved second origin to the
    // same request; the first scope is never expanded by accepting a redirect.
    let other = url("https://other.example/");
    let separate = registry
        .scope_approved_https_origin(&state, nav, &other)
        .unwrap();
    assert_eq!(separate.check(&registry, &state, nav, &other), Ok(()));
    assert_eq!(
        scope.check(&registry, &state, nav, &other),
        Err(HttpsScopeError::OtherOrigin)
    );
    assert!(registry.is_pending(nav));
}

#[test]
fn rejects_stale_requests_and_lookalike_registries_without_consuming_the_live_request() {
    let (state, w, [a, b]) = model();
    let mut r = Registry::default();
    let mut foreign = Registry::default();
    let view = ViewId::new(1).unwrap();
    let binding = r.bind(&state, w, a, view).unwrap();
    let nav = r.navigate(binding).unwrap();
    let scope = r
        .scope_approved_https_origin(&state, nav, &initial())
        .unwrap();
    let fb = foreign.bind(&state, w, a, view).unwrap();
    let other = foreign.navigate(fb).unwrap();
    assert_eq!(nav.id(), other.id());
    assert_eq!(
        scope.check(&foreign, &state, other, &initial()),
        Err(HttpsScopeError::StaleNavigation)
    );
    assert_eq!(
        scope.check(&foreign, &state, nav, &initial()),
        Err(HttpsScopeError::StaleNavigation)
    );
    let bb = r.bind(&state, w, b, ViewId::new(2).unwrap()).unwrap();
    let peer = r.navigate(bb).unwrap();
    assert_eq!(
        scope.check(&r, &state, peer, &initial()),
        Err(HttpsScopeError::StaleNavigation)
    );
    assert!(r.is_pending(peer));
    let newer = r.navigate(binding).unwrap();
    assert_eq!(
        scope.check(&r, &state, nav, &initial()),
        Err(HttpsScopeError::StaleNavigation)
    );
    assert_eq!(
        scope.check(&r, &state, newer, &initial()),
        Err(HttpsScopeError::StaleNavigation)
    );
    assert!(r.cancel(binding, newer));
    assert!(matches!(
        r.scope_approved_https_origin(&state, newer, &initial()),
        Err(HttpsScopeError::StaleNavigation)
    ));
}

#[test]
fn retained_binding_after_close_or_restore_is_not_the_same_live_opening() {
    let (mut state, w, [a, _]) = model();
    let mut r = Registry::default();
    let binding = r.bind(&state, w, a, ViewId::new(1).unwrap()).unwrap();
    let nav = r.navigate(binding).unwrap();
    let scope = r
        .scope_approved_https_origin(&state, nav, &initial())
        .unwrap();
    assert_eq!(scope.check(&r, &state.clone(), nav, &initial()), Ok(()));
    let (independent, _, _) = model();
    assert_eq!(
        scope.check(&r, &independent, nav, &initial()),
        Err(HttpsScopeError::StaleNavigation)
    );
    for cmd in [
        CloseTab {
            window_id: w,
            tab_id: a,
        },
        RestoreClosedTab {
            window_id: w,
            tab_id: a,
        },
    ] {
        state.dispatch(cmd).unwrap();
        assert!(r.is_pending(nav));
        assert_eq!(
            scope.check(&r, &state, nav, &initial()),
            Err(HttpsScopeError::StaleNavigation)
        );
        assert!(matches!(
            r.scope_approved_https_origin(&state, nav, &initial()),
            Err(HttpsScopeError::StaleNavigation)
        ));
    }
}
