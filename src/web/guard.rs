//! The request guard every request passes, static files and 404s included.

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::net;

/// Refuses requests that do not name this server, and (in phase 2) anything but reads.
///
/// - Exactly one `Host` header, and it must be `127.0.0.1:<port>` or `localhost:<port>`:
///   a DNS-rebinding page reaches us under its own name and gets `421`.
/// - An absolute-form request target (`GET http://host/ ...`) must name this server too.
/// - Only `GET` and `HEAD`: there is nothing to change yet, so there is no state-changing
///   request to forge. Phase 3 adds the `Origin` check and CSRF token here.
pub(super) async fn guard(State(port): State<u16>, req: Request, next: Next) -> Response {
    if !host_ok(&req, port) {
        return (
            StatusCode::MISDIRECTED_REQUEST,
            "This server only answers to its own address.",
        )
            .into_response();
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD")],
            "PhaseBoard's web UI is read-only for now.",
        )
            .into_response();
    }
    next.run(req).await
}

fn host_ok(req: &Request, port: u16) -> bool {
    let mut hosts = req.headers().get_all(header::HOST).iter();
    let (Some(host), None) = (hosts.next(), hosts.next()) else {
        return false;
    };
    let Ok(host) = host.to_str() else {
        return false;
    };
    if !net::is_allowed_host(host, port) {
        return false;
    }
    match req.uri().authority() {
        None => true,
        Some(authority) => net::is_allowed_host(authority.as_str(), port),
    }
}
