//! The web UI (`phaseboard serve`). Read-only in phase 2: every page shows what is in the
//! database; nothing can be changed from the browser yet.
//!
//! Safety, in order of the layers a request passes through:
//! - the listener binds to loopback only ([`net::bind_addr`]);
//! - [`guard`] refuses any request whose `Host` is not this server (DNS rebinding) and any
//!   method other than `GET`/`HEAD`;
//! - [`security_headers`] puts a strict Content-Security-Policy (no inline script or style)
//!   and the other headers on every response, refusals and 404s included;
//! - templates escape everything; Markdown goes through [`markdown::render`].

mod guard;
pub mod markdown;
mod pages;

use std::io;

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::get;

use crate::net;
use crate::repo::Repo;

/// Every route, with what it shows. The docs-drift test checks the README table against it.
pub const ROUTES: &[(&str, &str)] = &[
    (
        "/",
        "Projects with open/done task counts; `?archived=1` shows archived ones",
    ),
    (
        "/p/{KEY}",
        "Board: a column per stage; `?milestone={id}` filters",
    ),
    ("/p/{KEY}/board", "The board columns alone (auto-refresh)"),
    ("/t/{KEY-N}", "Task: fields, Markdown description, activity"),
    ("/static/app.css", "Stylesheet"),
    ("/static/app.js", "Auto-refresh script"),
];

/// Content-Security-Policy for every response: our own script and stylesheet only, nothing
/// inline, no framing, no plugins, forms only to ourselves.
pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
                       img-src 'self'; connect-src 'self'; base-uri 'none'; \
                       form-action 'self'; frame-ancestors 'none'";

#[derive(Clone)]
struct AppState {
    repo: Repo,
}

/// The whole web app for a server listening on `port` (the port is needed to check `Host`).
pub fn router(repo: Repo, port: u16) -> Router {
    Router::new()
        .route("/", get(pages::projects))
        .route("/p/{key}", get(pages::board))
        .route("/p/{key}/board", get(pages::board_fragment))
        .route("/t/{key}", get(pages::task))
        .route("/static/app.css", get(pages::app_css))
        .route("/static/app.js", get(pages::app_js))
        .fallback(pages::not_found)
        .with_state(AppState { repo })
        .layer(middleware::from_fn_with_state(port, guard::guard))
        .layer(middleware::map_response(security_headers))
}

async fn security_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    // Other sites' pages cannot pull our responses into their process (img/script loads),
    // nor keep a handle on a window of ours.
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), interest-cohort=()"),
    );
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    res
}

/// Why `serve` could not start.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error(
        "port {0} on 127.0.0.1 is already in use. Is PhaseBoard already running? \
         Open http://127.0.0.1:{0}/ or close the other program."
    )]
    PortInUse(u16),
    #[error("cannot listen on 127.0.0.1:{0}: {1}")]
    Bind(u16, io::Error),
    #[error("server stopped: {0}")]
    Io(#[from] io::Error),
}

/// Serves the web UI on `127.0.0.1:port` until Ctrl+C.
///
/// # Errors
/// When the port is taken or the server fails.
pub async fn serve(repo: Repo, port: u16) -> Result<(), ServeError> {
    let addr = net::bind_addr(port);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| match e.kind() {
            io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied => {
                ServeError::PortInUse(port)
            }
            _ => ServeError::Bind(port, e),
        })?;
    eprintln!("PhaseBoard is running at http://{addr}/ (press Ctrl+C to stop)");
    axum::serve(listener, router(repo, port))
        .with_graceful_shutdown(async {
            // If Ctrl+C cannot be watched, keep serving; closing the window still stops it.
            if tokio::signal::ctrl_c().await.is_err() {
                std::future::pending::<()>().await;
            }
        })
        .await?;
    eprintln!("PhaseBoard stopped.");
    Ok(())
}
