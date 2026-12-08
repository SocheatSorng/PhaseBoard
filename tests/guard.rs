//! The write guard: what a state-changing request needs before any handler sees it. Driven
//! through `web::protect` with a stand-in `POST` route, so the real guard is tested without a
//! test-only route in the real router.

mod common;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::post;
use common::{own_host, send};
use phaseboard::net::DEFAULT_PORT;
use phaseboard::web::{self, CsrfToken, MAX_BODY};

/// A protected app whose only route echoes the form body it was given.
fn echo_app() -> (Router, CsrfToken) {
    let token = CsrfToken::generate().unwrap();
    let routes = Router::new().route("/echo", post(|body: String| async move { body }));
    (web::protect(routes, DEFAULT_PORT, token.clone()), token)
}

fn own_origin() -> String {
    format!("http://{}", own_host())
}

/// A same-origin form post, the way a browser sends one.
fn form_post() -> axum::http::request::Builder {
    Request::post("/echo")
        .header("host", own_host())
        .header("origin", own_origin())
        .header("sec-fetch-site", "same-origin")
        .header("content-type", "application/x-www-form-urlencoded")
}

#[tokio::test]
async fn a_good_form_post_passes_with_its_body() {
    let (app, token) = echo_app();
    let body = format!("title=Hello+world&_csrf={}", token.as_str());
    let r = send(&app, form_post().body(Body::from(body.clone())).unwrap()).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body, body, "the handler gets the whole body");
}

#[tokio::test]
async fn a_good_fetch_with_the_header_token_passes() {
    let (app, token) = echo_app();
    let req = Request::post("/echo")
        .header("host", own_host())
        .header("origin", own_origin())
        .header("x-phaseboard-csrf", token.as_str())
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from("stage=Done"))
        .unwrap();
    let r = send(&app, req).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.body, "stage=Done");
}

#[tokio::test]
async fn sec_fetch_site_is_optional_but_must_be_same_origin() {
    let (app, token) = echo_app();
    let body = format!("_csrf={}", token.as_str());
    let without = Request::post("/echo")
        .header("host", own_host())
        .header("origin", own_origin())
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body.clone()))
        .unwrap();
    assert_eq!(send(&app, without).await.status, StatusCode::OK);
    for site in ["cross-site", "same-site", "none", ""] {
        let req = Request::post("/echo")
            .header("host", own_host())
            .header("origin", own_origin())
            .header("sec-fetch-site", site)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(body.clone()))
            .unwrap();
        assert_eq!(
            send(&app, req).await.status,
            StatusCode::FORBIDDEN,
            "{site:?}"
        );
    }
}

#[tokio::test]
async fn origin_must_be_present_and_ours() {
    let (app, token) = echo_app();
    let body = format!("_csrf={}", token.as_str());
    let p = DEFAULT_PORT;
    let bad: [Option<String>; 6] = [
        None,
        Some("null".into()),
        Some(format!("http://evil.example:{p}")),
        Some(format!("https://127.0.0.1:{p}")),
        Some(format!("http://127.0.0.1:{}", p + 1)),
        Some(format!("http://127.0.0.1:{p}.evil.example")),
    ];
    for origin in bad {
        let mut req = Request::post("/echo")
            .header("host", own_host())
            .header("content-type", "application/x-www-form-urlencoded");
        if let Some(o) = &origin {
            req = req.header("origin", o);
        }
        let r = send(&app, req.body(Body::from(body.clone())).unwrap()).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "Origin {origin:?}");
        assert!(r.body.contains("own page"), "{}", r.body);
    }
    // Two Origin headers, one of them ours: refused.
    let req = form_post()
        .header("origin", "http://evil.example")
        .body(Body::from(body))
        .unwrap();
    assert_eq!(send(&app, req).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_token_must_be_present_and_right() {
    let (app, token) = echo_app();
    let other = CsrfToken::generate().unwrap();
    let good = token.as_str();
    let bodies = [
        "title=x".to_string(),
        "_csrf=".to_string(),
        format!("_csrf={}", other.as_str()),
        format!("_csrf={}", &good[..good.len() - 1]),
        format!("_csrf={good}0"),
        format!("_csrf={}", good.to_ascii_uppercase()),
        // Two tokens: refused even when one is right.
        format!("_csrf={good}&_csrf={}", other.as_str()),
        format!("_csrf={good}&_csrf={good}"),
    ];
    for body in bodies {
        let r = send(&app, form_post().body(Body::from(body.clone())).unwrap()).await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{body}");
        assert!(r.body.contains("Reload the page"), "{}", r.body);
    }
}

#[tokio::test]
async fn a_wrong_header_token_is_not_rescued_by_the_form() {
    let (app, token) = echo_app();
    let other = CsrfToken::generate().unwrap();
    let body = format!("_csrf={}", token.as_str());
    let req = form_post()
        .header("x-phaseboard-csrf", other.as_str())
        .body(Body::from(body))
        .unwrap();
    assert_eq!(send(&app, req).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_form_token_is_only_read_from_a_urlencoded_body() {
    let (app, token) = echo_app();
    let body = format!("_csrf={}", token.as_str());
    for ct in [
        "text/plain",
        "multipart/form-data; boundary=x",
        "application/json",
    ] {
        let req = Request::post("/echo")
            .header("host", own_host())
            .header("origin", own_origin())
            .header("content-type", ct)
            .body(Body::from(body.clone()))
            .unwrap();
        assert_eq!(send(&app, req).await.status, StatusCode::FORBIDDEN, "{ct}");
    }
}

#[tokio::test]
async fn an_oversized_body_is_refused() {
    let (app, token) = echo_app();
    let body = format!("_csrf={}&d={}", token.as_str(), "x".repeat(MAX_BODY));
    let r = send(&app, form_post().body(Body::from(body)).unwrap()).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // Just under the limit passes: the longest description fits.
    let pad = MAX_BODY - format!("_csrf={}&d=", token.as_str()).len();
    let body = format!("_csrf={}&d={}", token.as_str(), "x".repeat(pad));
    let r = send(&app, form_post().body(Body::from(body)).unwrap()).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[test]
fn the_body_limit_fits_the_longest_description() {
    // Worst case: every character 4 UTF-8 bytes, each percent-encoded as 3.
    let worst = phaseboard::repo::validate::DESCRIPTION_MAX * 4 * 3;
    assert!(MAX_BODY > worst, "{MAX_BODY} <= {worst}");
}

#[tokio::test]
async fn other_methods_are_refused() {
    let (app, token) = echo_app();
    for method in ["PUT", "PATCH", "DELETE", "OPTIONS", "TRACE", "CONNECT"] {
        let req = Request::builder()
            .method(method)
            .uri("/echo")
            .header("host", own_host())
            .header("origin", own_origin())
            .header("x-phaseboard-csrf", token.as_str())
            .body(Body::empty())
            .unwrap();
        let r = send(&app, req).await;
        assert_eq!(r.status, StatusCode::METHOD_NOT_ALLOWED, "{method}");
        assert_eq!(r.header("allow"), "GET, HEAD, POST", "{method}");
    }
}

#[tokio::test]
async fn a_foreign_host_is_refused_before_anything_else() {
    let (app, token) = echo_app();
    let req = Request::post("/echo")
        .header("host", "evil.example")
        .header("origin", "http://evil.example")
        .header("x-phaseboard-csrf", token.as_str())
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        send(&app, req).await.status,
        StatusCode::MISDIRECTED_REQUEST
    );
}

#[tokio::test]
async fn refusals_carry_the_security_headers() {
    let (app, _) = echo_app();
    let req = form_post().body(Body::from("x=1")).unwrap();
    let r = send(&app, req).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(
        r.header("content-security-policy")
            .contains("default-src 'none'")
    );
    assert_eq!(r.header("x-frame-options"), "DENY");
}

#[test]
fn tokens_are_long_random_hex() {
    let a = CsrfToken::generate().unwrap();
    let b = CsrfToken::generate().unwrap();
    assert_eq!(a.as_str().len(), 64);
    assert!(
        a.as_str()
            .chars()
            .all(|c| matches!(c, '0'..='9' | 'a'..='f'))
    );
    assert_ne!(a.as_str(), b.as_str());
}

// From the phase 3 security review: branches of the guard that had no test.

#[tokio::test]
async fn an_absolute_uri_naming_another_host_is_refused() {
    let (app, token) = echo_app();
    let req = Request::post("http://evil.example/echo")
        .header("host", own_host())
        .header("origin", own_origin())
        .header("x-phaseboard-csrf", token.as_str())
        .body(Body::from("x=1"))
        .unwrap();
    assert_eq!(
        send(&app, req).await.status,
        StatusCode::MISDIRECTED_REQUEST
    );
}

#[tokio::test]
async fn a_second_host_header_is_refused_on_post() {
    let (app, token) = echo_app();
    let req = form_post()
        .header("host", "evil.example")
        .header("x-phaseboard-csrf", token.as_str())
        .body(Body::from("x=1"))
        .unwrap();
    assert_eq!(
        send(&app, req).await.status,
        StatusCode::MISDIRECTED_REQUEST
    );
}

#[tokio::test]
async fn a_declared_length_over_the_limit_is_refused_before_reading() {
    let (app, token) = echo_app();
    let req = form_post()
        .header("x-phaseboard-csrf", token.as_str())
        .header("content-length", (MAX_BODY + 1).to_string())
        .body(Body::from("x=1"))
        .unwrap();
    assert_eq!(send(&app, req).await.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[test]
fn the_body_limit_fits_the_largest_task_form() {
    use phaseboard::repo::validate::{DESCRIPTION_MAX, TAG_MAX, TAGS_MAX, TITLE_MAX};
    // Worst case per character: 4 UTF-8 bytes, each percent-encoded as 3. Tags may be sent
    // up to 4 times over (duplicates are dropped later) plus a ", " between them.
    let chars = DESCRIPTION_MAX + TITLE_MAX + TAGS_MAX * 4 * TAG_MAX;
    let separators = TAGS_MAX * 4 * 6;
    let other_fields = 1024; // names, token, stage, milestone, priority, date, version
    let worst = chars * 4 * 3 + separators + other_fields;
    assert!(MAX_BODY > worst, "{MAX_BODY} <= {worst}");
}
