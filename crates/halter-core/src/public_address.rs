//! Which addresses the proxy may connect to: those on the public internet only.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Metadata services that sit outside the private and link-local ranges. Each hands out the
/// cloud machine's credentials to anything that asks.
const METADATA_ADDRESSES: [Ipv4Addr; 2] = [
    // Azure's wire server.
    Ipv4Addr::new(168, 63, 129, 16),
    // Oracle Cloud's metadata service on some machines.
    Ipv4Addr::new(192, 0, 0, 192),
];

/// Whether `address` may be on the public internet: not a loopback, unspecified, private or
/// shared address, a link-local or metadata address, a multicast group or a reserved one, or
/// an IPv6 form that wraps one of those. Ranges set aside for documentation and benchmarks
/// count as public, since they lead nowhere.
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    let this_network = first == 0;
    let shared = first == 100 && (64..128).contains(&second);
    let reserved = first >= 240;
    !(this_network
        || address.is_loopback()
        || address.is_private()
        || shared
        || address.is_link_local()
        || address.is_multicast()
        || reserved
        || METADATA_ADDRESSES.contains(&address))
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    if let Some(wrapped) = wrapped_v4(segments) {
        return is_public_v4(wrapped);
    }
    let unique_local = segments[0] & 0xfe00 == 0xfc00;
    let link_local = segments[0] & 0xffc0 == 0xfe80;
    let site_local = segments[0] & 0xffc0 == 0xfec0;
    let multicast = segments[0] & 0xff00 == 0xff00;
    // Teredo hides the client's IPv4 address, so it cannot be checked.
    let teredo = segments[0] == 0x2001 && segments[1] == 0;
    let local_nat64 = segments[0] == 0x0064 && segments[1] == 0xff9b && segments[2] == 1;
    !(unique_local || link_local || site_local || multicast || teredo || local_nat64)
}

/// The IPv4 address an IPv6 address carries, in the forms that reach it: mapped, translated,
/// compatible (which also holds `::` and `::1`), NAT64 and 6to4.
fn wrapped_v4(segments: [u16; 8]) -> Option<Ipv4Addr> {
    let from = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        Ipv4Addr::new(a, b, c, d)
    };
    match segments {
        [0, 0, 0, 0, 0, 0 | 0xffff, high, low]
        | [0, 0, 0, 0, 0xffff, 0, high, low]
        | [0x0064, 0xff9b, 0, 0, 0, 0, high, low]
        | [0x2002, high, low, ..] => Some(from(high, low)),
        _ => None,
    }
}

/// Metadata services inside the private and shared ranges, which `is_on_a_private_network`
/// still keeps out.
const PRIVATE_METADATA_ADDRESSES: [IpAddr; 2] = [
    // Alibaba Cloud's metadata service, in the shared range.
    IpAddr::V4(Ipv4Addr::new(100, 100, 100, 200)),
    // Google Cloud's metadata server over IPv6, in the unique local range.
    IpAddr::V6(Ipv6Addr::new(0xfd20, 0x00ce, 0, 0, 0, 0, 0, 0x0254)),
];

/// AWS keeps its IPv6 metadata service and its pod credential agent in this unique local
/// network, `fd00:ec2::/64`, so all of it stays out.
const AWS_METADATA_NETWORK: [u16; 4] = [0xfd00, 0x0ec2, 0, 0];

/// Whether `address` is on this machine or a private network: a loopback, private or shared
/// address, an IPv6 unique local one, or an IPv6 form that wraps one of those. Metadata
/// services are not, wherever they sit, and neither are link-local addresses.
pub fn is_on_a_private_network(address: IpAddr) -> bool {
    if PRIVATE_METADATA_ADDRESSES.contains(&address)
        || PRIVATE_METADATA_ADDRESSES.contains(&reached_address(address))
    {
        return false;
    }
    match address {
        IpAddr::V4(address) => is_private_v4(address),
        IpAddr::V6(address) if address.is_loopback() => true,
        IpAddr::V6(address) => {
            let segments = address.segments();
            if let Some(wrapped) = wrapped_v4(segments) {
                return is_private_v4(wrapped);
            }
            segments[0] & 0xfe00 == 0xfc00 && segments[..4] != AWS_METADATA_NETWORK
        }
    }
}

fn is_private_v4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    let shared = first == 100 && (64..128).contains(&second);
    address.is_loopback() || address.is_private() || shared
}

/// The IPv4 address `address` reaches when it is an IPv6 form that wraps one, else `address`.
pub(crate) fn reached_address(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => wrapped_v4(v6.segments()).map_or(address, IpAddr::V4),
        IpAddr::V4(_) => address,
    }
}
