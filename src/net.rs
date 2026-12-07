//! Network safety rules. The web UI is reachable from this PC only, and only under its own
//! host name, so other machines and DNS-rebinding web pages cannot reach it.

use std::net::{Ipv4Addr, SocketAddr};

/// Port the web UI listens on.
pub const DEFAULT_PORT: u16 = 7878;

/// The only address the server ever binds to: loopback. There is deliberately no way to pick
/// another interface.
#[must_use]
pub fn bind_addr(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

/// True when an HTTP `Host` header names this server (`127.0.0.1:<port>` or
/// `localhost:<port>`). Anything else (a rebinding domain, another port, a missing port) is
/// refused.
#[must_use]
pub fn is_allowed_host(host: &str, port: u16) -> bool {
    let host = host.trim().to_ascii_lowercase();
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

/// True when an HTTP `Origin` header is this server's own origin.
#[must_use]
pub fn is_allowed_origin(origin: &str, port: u16) -> bool {
    origin
        .trim()
        .to_ascii_lowercase()
        .strip_prefix("http://")
        .is_some_and(|rest| is_allowed_host(rest, port))
}
