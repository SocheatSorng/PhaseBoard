//! Phase 4 timeouts: a body that never finishes arriving is refused after `BODY_TIMEOUT`
//! (`408`), any request after `REQUEST_TIMEOUT` (`503`), and a connection stuck in its
//! headers does not hold up anyone else. The first two run on tokio's paused clock, so they
//! take no real time.

mod common;

use std::convert::Infallible;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use common::{own_host, send};
use http_body::Frame;
use phaseboard::net::DEFAULT_PORT;
use phaseboard::web::{self, BODY_TIMEOUT, CsrfToken, REQUEST_TIMEOUT};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A request body whose bytes never come.
struct NeverArrives;

impl http_body::Body for NeverArrives {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        Poll::Pending
    }
}

/// A protected app with a `POST` that reads its body and a `GET` that never answers.
fn app() -> (Router, CsrfToken) {
    let token = CsrfToken::generate().unwrap();
    let routes = Router::new()
        .route("/echo", post(|body: String| async move { body }))
        .route(
            "/stuck",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(3600)).await;
                "late"
            }),
        );
    (web::protect(routes, DEFAULT_PORT, token.clone()), token)
}

#[test]
fn limits_are_as_documented() {
    assert_eq!(BODY_TIMEOUT, Duration::from_secs(10));
    assert_eq!(REQUEST_TIMEOUT, Duration::from_secs(30));
}

#[tokio::test(start_paused = true)]
async fn a_body_that_never_arrives_is_refused() {
    let (app, token) = app();
    let start = tokio::time::Instant::now();
    let req = Request::post("/echo")
        .header("host", own_host())
        .header("origin", format!("http://{}", own_host()))
        .header("x-phaseboard-csrf", token.as_str())
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::new(NeverArrives))
        .unwrap();
    let r = send(&app, req).await;
    assert_eq!(r.status, StatusCode::REQUEST_TIMEOUT, "{}", r.body);
    assert!(r.body.contains("took too long to arrive"));
    let waited = start.elapsed();
    assert!(
        waited >= BODY_TIMEOUT && waited < REQUEST_TIMEOUT,
        "{waited:?}"
    );
    // The security headers are still there.
    assert!(
        r.header("content-security-policy")
            .contains("default-src 'none'")
    );
}

#[tokio::test(start_paused = true)]
async fn a_request_that_takes_too_long_is_cut_off() {
    let (app, _token) = app();
    let start = tokio::time::Instant::now();
    let req = Request::get("/stuck")
        .header("host", own_host())
        .body(Body::empty())
        .unwrap();
    let r = send(&app, req).await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE, "{}", r.body);
    assert!(r.body.contains("took too long to answer"));
    assert!(start.elapsed() >= REQUEST_TIMEOUT);
    assert!(start.elapsed() < Duration::from_secs(3600));
    assert!(
        r.header("content-security-policy")
            .contains("default-src 'none'")
    );
}

/// Sends one raw HTTP/1.1 request on a new connection and returns the status line.
async fn status_line(addr: std::net::SocketAddr, host: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET / HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out.lines().next().unwrap_or_default().to_string()
}

#[tokio::test]
async fn a_connection_stuck_in_its_headers_holds_up_no_one() {
    // The same setup as `phaseboard serve`: axum::serve on the real router.
    let dir = tempfile::tempdir().unwrap();
    let pool = phaseboard::db::open(&dir.path().join("t.db"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = web::router(
        phaseboard::repo::Repo::new(pool, phaseboard::repo::Actor::Web),
        addr.port(),
        CsrfToken::generate().unwrap(),
    );
    tokio::spawn(async move { axum::serve(listener, router).await });

    // Several clients that start a request and never finish its headers.
    let mut stuck = Vec::new();
    for _ in 0..8 {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:")
            .await
            .unwrap();
        stuck.push(s);
    }
    let host = format!("127.0.0.1:{}", addr.port());
    let line = tokio::time::timeout(Duration::from_secs(5), status_line(addr, &host))
        .await
        .expect("a normal request was held up");
    assert_eq!(line, "HTTP/1.1 200 OK");
    drop(stuck);
}
