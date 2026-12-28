//! Browser-origin checks and startup address announcement.

use super::*;

/// Best-effort LAN address for the pairing URL. Connecting a UDP socket sends
/// no packets; it only asks the routing table which local address would be used.
pub(super) fn local_ip() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|a| a.ip())
}

/// Print the URL and pairing code to the console.
pub fn announce(port: u16) {
    let code = auth().pair_code();
    match local_ip() {
        Some(ip) => eprintln!("web: http://{}:{}  pairing code: {}", ip, port, code),
        None => eprintln!("web: port {}  pairing code: {}", port, code),
    }
}

pub(super) fn header_str(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The `Host` of an `Origin` header, or the whole value when it has no scheme.
pub(super) fn origin_host(origin: &str) -> &str {
    origin
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(origin)
}

/// Whether the request's `Origin` (if any) is the same host as `Host`.
pub(super) fn origin_matches_host(headers: &HeaderMap) -> bool {
    match (
        header_str(headers, header::HOST),
        header_str(headers, header::ORIGIN),
    ) {
        (_, None) => true,
        (Some(host), Some(origin)) => origin_host(origin).eq_ignore_ascii_case(host),
        (None, Some(_)) => false,
    }
}
