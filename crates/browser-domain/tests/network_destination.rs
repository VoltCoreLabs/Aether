use browser_domain::network_destination::{
    EndpointClass::{Excluded, NeedsPolicy},
    classify_endpoint,
};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, SocketAddrV6};

fn endpoint(ip: &str) -> SocketAddr {
    SocketAddr::new(ip.parse::<IpAddr>().unwrap(), 443)
}

#[test]
fn excludes_local_special_and_reserved_v4_including_public_special_assignments() {
    for ip in [
        "0.255.255.255",
        "10.0.0.0",
        "10.255.255.255",
        "100.64.0.0",
        "100.127.255.255",
        "127.255.255.255",
        "169.254.0.1",
        "172.16.0.0",
        "172.31.255.255",
        "192.0.0.9",
        "192.0.0.170",
        "192.0.2.1",
        "192.31.196.1",
        "192.52.193.4",
        "192.88.99.2",
        "192.168.1.1",
        "192.175.48.1",
        "198.18.0.0",
        "198.19.255.255",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "239.255.255.255",
        "240.0.0.0",
        "255.255.255.255",
    ] {
        assert_eq!(classify_endpoint(endpoint(ip)), Excluded, "{ip}");
    }
    for ip in [
        "1.1.1.1",
        "100.63.255.255",
        "100.128.0.0",
        "172.15.255.255",
        "172.32.0.0",
        "198.17.255.255",
        "198.20.0.0",
    ] {
        assert_eq!(classify_endpoint(endpoint(ip)), NeedsPolicy, "{ip}");
    }
}

#[test]
fn ipv6_requires_an_allocated_ordinary_range_not_just_any_unicast() {
    for ip in [
        "::",
        "::1",
        "::ffff:10.0.0.1",
        "::ffff:1.1.1.1",
        "64:ff9b::1",
        "64:ff9b:1::1",
        "100::1",
        "100:0:0:1::1",
        "2001::1",
        "2001:1::1",
        "2001:db8::1",
        "2001:1000::1",
        "2001:4e00::",
        "2002::1",
        "2620:4f:8000::1",
        "3000::1",
        "3ffe::1",
        "3fff::1",
        "5f00::1",
        "fc00::1",
        "fdff::1",
        "fe80::1",
        "fec0::1",
        "ff0e::1",
    ] {
        assert_eq!(classify_endpoint(endpoint(ip)), Excluded, "{ip}");
    }
    for ip in [
        "2001:200::1",
        "2001:db9::1",
        "2001:4860::1",
        "2400::1",
        "241f::1",
        "2606:4700::1",
        "2620:4f:8001::1",
        "2a10::1",
        "2c00::1",
    ] {
        assert_eq!(classify_endpoint(endpoint(ip)), NeedsPolicy, "{ip}");
    }
}

#[test]
fn rejects_unusable_port_or_ipv6_route_metadata_without_returning_the_address() {
    let v6: Ipv6Addr = "2606:4700::1".parse().unwrap();
    for addr in [
        SocketAddrV6::new(v6, 443, 0, 7),
        SocketAddrV6::new(v6, 443, 1, 0),
        SocketAddrV6::new(v6, 0, 0, 0),
    ] {
        assert_eq!(classify_endpoint(SocketAddr::V6(addr)), Excluded);
    }
    let mut v4 = endpoint("1.1.1.1");
    v4.set_port(0);
    assert_eq!(classify_endpoint(v4), Excluded);
    v4.set_port(8443);
    assert_eq!(classify_endpoint(v4), NeedsPolicy); // The caller must still check its approved origin/port.
}
