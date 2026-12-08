//! The request guard every request passes, static files and 404s included. It runs before
//! routing, so no handler can forget a check.

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::{BODY_TIMEOUT, CsrfToken, MAX_BODY, REQUEST_TIMEOUT};
use crate::net;

/// The header `app.js` sends the token in.
pub const CSRF_HEADER: &str = "x-phaseboard-csrf";
/// The hidden form field the token travels in.
pub const CSRF_FIELD: &str = "_csrf";

#[derive(Clone)]
pub(super) struct GuardConfig {
    pub port: u16,
    pub token: CsrfToken,
}

/// Refuses requests that do not name this server, and state changes that did not come from
/// one of its own pages.
///
/// - Exactly one `Host` header, and it must be `127.0.0.1:<port>` or `localhost:<port>`:
///   a DNS-rebinding page reaches us under its own name and gets `421`.
/// - An absolute-form request target (`GET http://host/ ...`) must name this server too.
/// - `GET` and `HEAD` pass. `POST` needs all of the following, anything else is `405`:
///   - exactly one `Origin`, and it is this server (a missing or `null` one is refused);
///   - `Sec-Fetch-Site`, when the browser sends it, is `same-origin`;
///   - a body of at most [`MAX_BODY`] bytes (`413`) that arrives within [`BODY_TIMEOUT`]
///     (`408`);
///   - the CSRF token, in the [`CSRF_HEADER`] header or, without that header, as the one
///     [`CSRF_FIELD`] field of a urlencoded body. Compared in constant time.
pub(super) async fn guard(State(cfg): State<GuardConfig>, req: Request, next: Next) -> Response {
    if !host_ok(&req, cfg.port) {
        return (
            StatusCode::MISDIRECTED_REQUEST,
            "This server only answers to its own address.",
        )
            .into_response();
    }
    match *req.method() {
        Method::GET | Method::HEAD => return next.run(req).await,
        Method::POST => {}
        _ => {
            return (
                StatusCode::METHOD_NOT_ALLOWED,
                [(header::ALLOW, "GET, HEAD, POST")],
                "PhaseBoard only accepts GET, HEAD and POST.",
            )
                .into_response();
        }
    }
    if !origin_ok(req.headers(), cfg.port) {
        return forbidden(
            "This change did not come from PhaseBoard's own page, so it was refused.",
        );
    }
    let (parts, body) = req.into_parts();
    let too_big = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|n| n > MAX_BODY);
    if too_big {
        return payload_too_large();
    }
    let bytes = match tokio::time::timeout(BODY_TIMEOUT, axum::body::to_bytes(body, MAX_BODY)).await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return payload_too_large(),
        Err(_) => {
            return (
                StatusCode::REQUEST_TIMEOUT,
                "This request took too long to arrive, so it was refused. Try again.",
            )
                .into_response();
        }
    };
    if !token_ok(&parts.headers, &bytes, &cfg.token) {
        return forbidden(
            "This form has expired (PhaseBoard was restarted) or did not come from its own \
             page. Reload the page and try again.",
        );
    }
    next.run(Request::from_parts(parts, Body::from(bytes)))
        .await
}

/// Answers `503` when a request is not done within [`REQUEST_TIMEOUT`]. Runs outside the
/// guard, so it also limits the guard's own body read (which has its shorter limit).
pub(super) async fn time_limit(req: Request, next: Next) -> Response {
    match tokio::time::timeout(REQUEST_TIMEOUT, next.run(req)).await {
        Ok(res) => res,
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "PhaseBoard took too long to answer this request. Try again.",
        )
            .into_response(),
    }
}

fn forbidden(message: &'static str) -> Response {
    (StatusCode::FORBIDDEN, message).into_response()
}

fn payload_too_large() -> Response {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        "This request is too large or was cut short.",
    )
        .into_response()
}

fn host_ok(req: &Request, port: u16) -> bool {
    let Some(host) = single(req.headers(), header::HOST) else {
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

fn origin_ok(headers: &HeaderMap, port: u16) -> bool {
    let Some(origin) = single(headers, header::ORIGIN) else {
        return false;
    };
    if !net::is_allowed_origin(origin, port) {
        return false;
    }
    let mut sites = headers.get_all("sec-fetch-site").iter();
    match (sites.next(), sites.next()) {
        (None, _) => true,
        (Some(site), None) => site.as_bytes() == b"same-origin",
        (Some(_), Some(_)) => false,
    }
}

fn token_ok(headers: &HeaderMap, body: &[u8], token: &CsrfToken) -> bool {
    if headers.contains_key(CSRF_HEADER) {
        return single(headers, CSRF_HEADER).is_some_and(|t| token.matches(t));
    }
    let urlencoded = single(headers, header::CONTENT_TYPE).is_some_and(|ct| {
        ct.split(';').next().is_some_and(|m| {
            m.trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        })
    });
    if !urlencoded {
        return false;
    }
    let mut found = form_urlencoded::parse(body).filter(|(k, _)| k == CSRF_FIELD);
    match (found.next(), found.next()) {
        (Some((_, t)), None) => token.matches(&t),
        _ => false,
    }
}

/// The value of a header that must appear exactly once, as text.
fn single(headers: &HeaderMap, name: impl axum::http::header::AsHeaderName) -> Option<&str> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (Some(v), None) => v.to_str().ok(),
        _ => None,
    }
}
