//! In-process scope comparison for a navigation known to the trusted owner.
//! This is not a network permission, an IPC credential or a TLS result.

use std::{ptr, sync::Arc};
use url::{Origin, Url};

use super::{Navigation, Registry};
use crate::BrowserState;

/// Contains no supplied URL, host, user info or query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpsScopeError {
    StaleNavigation,
    InvalidHttpsTarget,
    OtherOrigin,
}

/// A trusted owner's previously approved HTTPS origin for one pending
/// navigation. Stores no path, query or fragment. Do not send it over IPC.
pub struct HttpsNavigationScope {
    navigation: Navigation,
    origin: Origin,
}

impl Registry {
    /// Bind an origin *already approved elsewhere by the trusted owner*.
    /// Never issue this just because a page requested a redirect. The caller
    /// must supply the actual current model, not an earlier snapshot.
    pub fn scope_approved_https_origin(
        &self,
        state: &BrowserState,
        navigation: Navigation,
        approved: &Url,
    ) -> Result<HttpsNavigationScope, HttpsScopeError> {
        self.require_live_navigation(state, navigation)?;
        Ok(HttpsNavigationScope {
            navigation,
            origin: https_origin(approved)?,
        })
    }

    fn require_live_navigation(
        &self,
        state: &BrowserState,
        navigation: Navigation,
    ) -> Result<(), HttpsScopeError> {
        let binding = navigation.binding();
        let current = self.is_pending(navigation)
            && self.by_tab.get(&binding.tab).is_some_and(|bound| {
                bound.binding == binding
                    && state.tab(binding.tab).is_some_and(|tab| {
                        tab.window_id() == binding.window
                            && ptr::eq(bound.opening.as_ptr(), Arc::as_ptr(&tab.opening))
                    })
            });
        if current {
            Ok(())
        } else {
            Err(HttpsScopeError::StaleNavigation)
        }
    }
}

impl HttpsNavigationScope {
    /// Compare a fully resolved candidate with the approved origin for the
    /// observed navigation. A cross-origin transition needs an independently
    /// approved scope; checking never adds it or modifies the registry.
    ///
    /// Does not evaluate DNS/IP address space, certificates, redirect limits,
    /// mixed content, sandboxing or request permissions. A match does not
    /// authorize a connection. Local-only runtime policy remains unchanged.
    pub fn check(
        &self,
        registry: &Registry,
        state: &BrowserState,
        observed: Navigation,
        candidate: &Url,
    ) -> Result<(), HttpsScopeError> {
        if observed != self.navigation {
            return Err(HttpsScopeError::StaleNavigation);
        }
        registry.require_live_navigation(state, observed)?;
        if https_origin(candidate)? == self.origin {
            Ok(())
        } else {
            Err(HttpsScopeError::OtherOrigin)
        }
    }
}

fn https_origin(url: &Url) -> Result<Origin, HttpsScopeError> {
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(HttpsScopeError::InvalidHttpsTarget);
    }
    Ok(url.origin())
}
