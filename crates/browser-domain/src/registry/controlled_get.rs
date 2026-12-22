//! One trusted owner and one in-process worker job. Nothing here opens a connection,
//! authenticates a Servo callback, sends HTTP, presents a document or records history.
use super::{EngineEpoch, HttpsNavigationScope, Navigation, Registry};
use crate::{
    BrowserState, ProfileId, ProfileMode,
    network_destination::{EndpointClass, classify_endpoint},
};
use std::{
    net::SocketAddr,
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use url::{Host, Url};

pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GetError {
    Busy,
    Stale,
    Unrelated,
    Cancelled,
    PrivateProfile,
    Target,
    Response,
    Limit,
    Incomplete,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseKind {
    PlainUtf8,
    HtmlUtf8,
}

/// One trusted owner keeps this slot and calls cancel on abandonment or worker
/// failure. Never share it with content. New work cannot silently replace old work.
#[derive(Default)]
pub struct GetSlot {
    current: Option<Pending>,
}

struct Target {
    revoked: AtomicBool,
    url: Url,
    endpoint: SocketAddr,
}
struct Pending {
    id: Arc<Target>,
    scope: HttpsNavigationScope,
    nav: Navigation,
    epoch: EngineEpoch,
    owner: ProfileId,
    opening: Weak<()>,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.id.revoked.store(true, Ordering::Release);
    }
}
/// Move this into the trusted worker exactly once. No Clone, serde, raw Debug,
/// header map, cookie jar, redirect, method override, proxy or request-body fields.
pub struct GetTask {
    id: Arc<Target>,
}
pub struct ResponseBuilder {
    id: Arc<Target>,
    kind: ResponseKind,
    expected: usize,
    bytes: Vec<u8>,
}
/// Only a complete, validated representation can be returned. No public constructor.
pub struct GetReceipt {
    id: Arc<Target>,
    body: AcceptedBody,
}
/// Inert bytes: even HTML is not a trusted internal document.
pub struct AcceptedBody {
    kind: ResponseKind,
    bytes: Vec<u8>,
}

impl GetSlot {
    /// The caller must have *independently* approved this exact target and pinned
    /// endpoint for one top-level GET; an origin or a DNS answer is not approval.
    /// No credentials, proxy, redirects, subresources or live renderer callbacks
    /// are supported. Transport must still enforce the peer, issuer/hostname TLS
    /// checks and I/O limits; this object cannot verify anyone's network I/O.
    pub fn issue(
        &mut self,
        registry: &Registry,
        state: &BrowserState,
        nav: Navigation,
        scope: HttpsNavigationScope,
        approved_url: Url,
        endpoint: SocketAddr,
    ) -> Result<GetTask, GetError> {
        if self.current.is_some() {
            return Err(GetError::Busy);
        }
        if !matches!(approved_url.host(), Some(Host::Domain(_)))
            || approved_url.fragment().is_some()
            || approved_url.port_or_known_default() != Some(endpoint.port())
            || classify_endpoint(endpoint) != EndpointClass::NeedsPolicy
        {
            return Err(GetError::Target);
        }
        scope
            .check(registry, state, nav, &approved_url)
            .map_err(|error| match error {
                super::HttpsScopeError::StaleNavigation => GetError::Stale,
                _ => GetError::Target,
            })?;
        let owner = state
            .window(nav.binding().window)
            .ok_or(GetError::Stale)?
            .profile_id();
        let profile = state.profile(owner).ok_or(GetError::Stale)?;
        if profile.mode() != ProfileMode::Regular {
            return Err(GetError::PrivateProfile);
        }
        let id = Arc::new(Target {
            revoked: AtomicBool::new(false),
            url: approved_url,
            endpoint,
        });
        self.current = Some(Pending {
            id: Arc::clone(&id),
            scope,
            nav,
            epoch: registry.engine_epoch(),
            owner,
            opening: Arc::downgrade(&profile.opening),
        });
        Ok(GetTask { id })
    }
    /// Revoke this slot before reuse. This does not abort any network operation.
    pub fn cancel(&mut self) {
        self.current = None;
    }
    /// Consume only this slot's exact job, not another job for an identical URL.
    /// Call with the current live model/registry; never with a saved snapshot.
    pub fn accept(
        &mut self,
        registry: &Registry,
        state: &BrowserState,
        receipt: GetReceipt,
    ) -> Result<AcceptedBody, GetError> {
        let p = self
            .current
            .as_ref()
            .filter(|p| Arc::ptr_eq(&p.id, &receipt.id))
            .ok_or(GetError::Unrelated)?;
        if registry.engine_epoch() != p.epoch
            || !state
                .window(p.nav.binding().window)
                .is_some_and(|w| w.profile_id() == p.owner)
            || !state.profile(p.owner).is_some_and(|profile| {
                profile.mode() == ProfileMode::Regular
                    && std::ptr::eq(p.opening.as_ptr(), Arc::as_ptr(&profile.opening))
            })
        {
            return Err(GetError::Stale);
        }
        p.scope
            .check(registry, state, p.nav, &p.id.url)
            .map_err(|_| GetError::Stale)?;
        self.current = None;
        Ok(receipt.body)
    }
}
impl GetTask {
    /// Poll before connecting/sending. False is not authority: the caller must
    /// revoke the slot on close/restart and separately cancel any live transport.
    pub fn is_cancelled(&self) -> bool {
        self.id.revoked.load(Ordering::Acquire)
    }
    /// Exact approved URL, including path/query. Sensitive: do not log.
    pub fn url(&self) -> &Url {
        &self.id.url
    }
    /// Trusted worker must use this socket address without resolving the name again.
    /// The TLS name comes from url(), not from this address.
    pub fn endpoint(&self) -> SocketAddr {
        self.id.endpoint
    }
    /// The trusted worker must validate one unambiguous Content-Length and an
    /// allowed UTF-8 content type from its completed response header, rejecting
    /// redirects, encodings and conflicting/unknown framing before this call.
    pub fn start_response(
        self,
        status: u16,
        kind: ResponseKind,
        expected_bytes: usize,
    ) -> Result<ResponseBuilder, GetError> {
        if self.is_cancelled() {
            return Err(GetError::Cancelled);
        }
        if status != 200 {
            return Err(GetError::Response);
        }
        if expected_bytes > MAX_RESPONSE_BYTES {
            return Err(GetError::Limit);
        }
        Ok(ResponseBuilder {
            id: self.id,
            kind,
            expected: expected_bytes,
            bytes: Vec::with_capacity(expected_bytes),
        })
    }
}
impl ResponseBuilder {
    /// Lets the trusted worker stop reading a revoked task between bounded I/O steps.
    pub fn is_cancelled(&self) -> bool {
        self.id.revoked.load(Ordering::Acquire)
    }
    /// Consumes the builder on error; no rejected prefix can subsequently finish.
    pub fn append(mut self, chunk: &[u8]) -> Result<Self, GetError> {
        if self.is_cancelled() {
            return Err(GetError::Cancelled);
        }
        if chunk.len() > self.expected - self.bytes.len() {
            return Err(GetError::Limit);
        }
        self.bytes.extend_from_slice(chunk);
        Ok(self)
    }
    pub fn finish(self) -> Result<GetReceipt, GetError> {
        if self.is_cancelled() {
            return Err(GetError::Cancelled);
        }
        if self.bytes.len() != self.expected {
            return Err(GetError::Incomplete);
        }
        if std::str::from_utf8(&self.bytes).is_err() {
            return Err(GetError::Response);
        }
        Ok(GetReceipt {
            id: self.id,
            body: AcceptedBody {
                kind: self.kind,
                bytes: self.bytes,
            },
        })
    }
}
impl AcceptedBody {
    pub fn kind(&self) -> ResponseKind {
        self.kind
    }
    /// Explicit disclosure to the trusted caller after exact completion. Do not log.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}
