//! Conservative address-space classification, not a connection permission.
//! Reviewed sources and update procedure: docs/security/network-destinations.md.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[must_use]
pub enum EndpointClass {
    /// Not a candidate for an ordinary external Web destination.
    Excluded,
    /// The concrete endpoint still needs trusted route, origin, port, TLS and
    /// request policy; this value is not a capability or a proof of reachability.
    NeedsPolicy,
}

/// Classify one literal or resolved address without DNS, I/O or logging. A
/// result for one address does not apply to another address or to a hostname.
pub fn classify_endpoint(endpoint: SocketAddr) -> EndpointClass {
    let candidate = endpoint.port() != 0
        && match endpoint {
            SocketAddr::V4(addr) => ordinary_v4(*addr.ip()),
            SocketAddr::V6(addr) => {
                addr.scope_id() == 0 && addr.flowinfo() == 0 && ordinary_v6(*addr.ip())
            }
        };
    if candidate {
        EndpointClass::NeedsPolicy
    } else {
        EndpointClass::Excluded
    }
}

fn ordinary_v4(ip: Ipv4Addr) -> bool {
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || matches!(
            ip.octets(),
            [0 | 224..=255, ..] // This network, multicast, reserved and broadcast.
            | [100, 64..=127, ..] // Shared address space.
            | [192, 0, 0, _] // Entire IETF protocol assignments block, including exceptions.
            | [192, 31, 196, _] | [192, 52, 193, _] // AS112 and AMT.
            | [192, 88, 99, _] | [192, 175, 48, _] // Deprecated relay and direct AS112.
            | [198, 18..=19, ..] // Benchmarking.
        ))
}

fn ordinary_v6(ip: Ipv6Addr) -> bool {
    let [a, b, c, ..] = ip.segments();
    // Two special assignments lie *inside* the ordinary RIR blocks below.
    if (a, b) == (0x2001, 0x0db8) || (a, b, c) == (0x2620, 0x004f, 0x8000) {
        return false;
    }
    // Positive snapshot of ordinary allocations only. Contiguous RIR ranges
    // are coalesced. Gaps, future allocations, mapped/translated IPv4, local
    // scopes, multicast, documentation, and special-purpose exceptions are
    // deliberately not candidates. Do not treat all of 2000::/3 as allocated.
    matches!((a,b),
        (0x2001, 0x0200..=0x0fff | 0x1200..=0x4dff | 0x5000..=0x5fff | 0x8000..=0xbfff)
        | (0x2003, 0..=0x3fff)
        | (0x2400..=0x241f | 0x2600..=0x260f | 0x2630..=0x263f | 0x2800..=0x280f | 0x2a00..=0x2a1f | 0x2c00..=0x2c0f, _)
        | (0x2610 | 0x2620, 0..=0x01ff)
    )
}
