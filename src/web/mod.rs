//! The web UI (`phaseboard serve`): pages that show the database, and forms that change it.
//!
//! Safety, in order of the layers a request passes through:
//! - the listener binds to loopback only ([`net::bind_addr`]);
//! - [`guard`] refuses any request whose `Host` is not this server (DNS rebinding), and any
//!   state change (`POST`) without this server's `Origin` and the per-run CSRF token;
//! - [`security_headers`] puts a strict Content-Security-Policy (no inline script or style)
//!   and the other headers on every response, refusals and 404s included;
//! - templates escape everything; Markdown goes through [`markdown::render`].

mod activity;
mod forms;
mod guard;
pub mod markdown;
mod pages;
mod purge;
mod search;

use std::io;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::{get, post};

use crate::net;
use crate::repo::Repo;

/// Every route: (path, methods, what it does). The docs-drift test checks the README table
/// against it, and the safety tests send a forged request to every `POST` route.
pub const ROUTES: &[(&str, &str, &str)] = &[
    (
        "/",
        "GET",
        "Projects with open/done task counts; `?archived=1` shows archived ones",
    ),
    ("/new", "GET, POST", "New project form / create it"),
    (
        "/search",
        "GET",
        "Search tasks in all projects (`?q=`; `?archived=1` includes archived)",
    ),
    (
        "/p/{KEY}",
        "GET",
        "Board: a column per stage; `?milestone={id}` filters",
    ),
    (
        "/p/{KEY}/board",
        "GET",
        "The board columns alone (auto-refresh)",
    ),
    (
        "/p/{KEY}/edit",
        "GET, POST",
        "Edit project: name, description, archived",
    ),
    ("/p/{KEY}/new", "GET, POST", "New task form / create it"),
    (
        "/p/{KEY}/activity",
        "GET",
        "Project activity, newest first; `?actor=web` or `?actor=mcp` filters",
    ),
    (
        "/p/{KEY}/milestones",
        "GET",
        "Milestones with due dates; links to new/edit",
    ),
    (
        "/p/{KEY}/milestones/new",
        "GET, POST",
        "New milestone form / create it",
    ),
    (
        "/m/{id}/edit",
        "GET, POST",
        "Edit milestone: name, description, due date, archived",
    ),
    (
        "/t/{KEY-N}",
        "GET",
        "Task: fields, Markdown description, activity",
    ),
    (
        "/t/{KEY-N}/edit",
        "GET, POST",
        "Edit task: all fields, stage, tags, archived",
    ),
    (
        "/t/{KEY-N}/purge",
        "GET, POST",
        "Purge an archived task for good (typed key, backup first)",
    ),
    (
        "/m/{id}/purge",
        "GET, POST",
        "Purge an archived milestone for good; its tasks stay",
    ),
    (
        "/p/{KEY}/purge",
        "GET, POST",
        "Purge an archived project and everything in it",
    ),
    (
        "/t/{KEY-N}/place",
        "POST",
        "Drag-and-drop: put the task in a stage before a card",
    ),
    ("/static/app.css", "GET", "Stylesheet"),
    (
        "/static/app.js",
        "GET",
        "Auto-refresh, drag-and-drop, local times and keyboard shortcuts",
    ),
];

/// Content-Security-Policy for every response: our own script and stylesheet only, nothing
/// inline, no framing, no plugins, forms only to ourselves.
pub const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
                       img-src 'self'; connect-src 'self'; base-uri 'none'; \
                       form-action 'self'; frame-ancestors 'none'";

/// The largest request body the guard reads. Big enough for the largest task form in the
/// worst case (every field at its limit, every character 4 UTF-8 bytes, each
/// percent-encoded: about 280 KB), small enough that a stray upload cannot fill memory.
pub const MAX_BODY: usize = 384 * 1024;

/// How long the guard waits for a request body to arrive in full (`408` after).
pub const BODY_TIMEOUT: Duration = Duration::from_secs(10);

/// How long any request may take, from its headers to the response (`503` after). A write
/// cut off by it is rolled back, unless it had already been saved.
///
/// Reading the headers themselves has no time limit (`axum::serve` sets no timer for
/// hyper's), so a client that never finishes its headers holds one connection; it does not
/// slow anyone else (tested). Only programs on this PC can connect, and those are outside
/// the threat model (`docs/spec.md`).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// The secret every state-changing request must carry: 32 random bytes made when the server
/// starts, as 64 lower-case hex characters. Pages put it in a hidden `_csrf` field and a
/// `<meta name="csrf-token">` tag; another site cannot read it (same-origin policy), so it
/// cannot forge a request that has it. A restart makes a new one, so old forms stop working.
#[derive(Clone)]
pub struct CsrfToken(Arc<str>);

impl CsrfToken {
    /// A new random token from the operating system's generator.
    ///
    /// # Errors
    /// When the operating system cannot provide random bytes.
    pub fn generate() -> Result<Self, getrandom::Error> {
        use std::fmt::Write as _;
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)?;
        let mut hex = String::with_capacity(64);
        for b in bytes {
            let _ = write!(hex, "{b:02x}");
        }
        Ok(Self(hex.into()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Constant-time comparison: how long it takes does not depend on where `given` differs.
    fn matches(&self, given: &str) -> bool {
        let (a, b) = (self.0.as_bytes(), given.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

#[derive(Clone)]
struct AppState {
    repo: Repo,
    csrf: CsrfToken,
}

/// The whole web app for a server listening on `port` (the port is needed to check `Host`
/// and `Origin`), with `token` as the CSRF token its pages hand out and its guard requires.
pub fn router(repo: Repo, port: u16, token: CsrfToken) -> Router {
    let routes = Router::new()
        .route("/", get(pages::projects))
        .route("/search", get(search::search))
        .route(
            "/new",
            get(forms::new_project_form).post(forms::create_project),
        )
        .route(
            "/p/{key}/edit",
            get(forms::edit_project_form).post(forms::update_project),
        )
        .route("/p/{key}/milestones", get(forms::milestones))
        .route("/p/{key}/activity", get(activity::project_activity))
        .route(
            "/p/{key}/milestones/new",
            get(forms::new_milestone_form).post(forms::create_milestone),
        )
        .route(
            "/m/{id}/edit",
            get(forms::edit_milestone_form).post(forms::update_milestone),
        )
        .route("/p/{key}", get(pages::board))
        .route("/p/{key}/board", get(pages::board_fragment))
        .route(
            "/p/{key}/new",
            get(forms::new_task_form).post(forms::create_task),
        )
        .route("/t/{key}", get(pages::task))
        .route("/t/{key}/place", post(pages::place_task))
        .route(
            "/t/{key}/edit",
            get(forms::edit_task_form).post(forms::update_task),
        )
        .route(
            "/t/{key}/purge",
            get(purge::task_form).post(purge::purge_task),
        )
        .route(
            "/m/{id}/purge",
            get(purge::milestone_form).post(purge::purge_milestone),
        )
        .route(
            "/p/{key}/purge",
            get(purge::project_form).post(purge::purge_project),
        )
        .route("/static/app.css", get(pages::app_css))
        .route("/static/app.js", get(pages::app_js))
        .fallback(pages::not_found)
        .with_state(AppState {
            repo,
            csrf: token.clone(),
        });
    protect(routes, port, token)
}

/// Puts `routes` behind the guard and the security headers. [`router`] uses it; it is public
/// so tests can prove the guard on a stand-in route.
pub fn protect(routes: Router, port: u16, token: CsrfToken) -> Router {
    routes
        .layer(middleware::from_fn_with_state(
            guard::GuardConfig { port, token },
            guard::guard,
        ))
        .layer(middleware::from_fn(guard::time_limit))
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
    // `same-origin`, not `no-referrer`: other sites still get no referrer, but our own POSTs
    // carry a real `Origin` (under `no-referrer` browsers send `Origin: null`, which the guard
    // must refuse).
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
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
    #[error("cannot make the CSRF token: {0}")]
    Random(getrandom::Error),
    #[error("server stopped: {0}")]
    Io(#[from] io::Error),
}

/// Serves the web UI on `127.0.0.1:port` until Ctrl+C.
///
/// # Errors
/// When the port is taken or the server fails.
pub async fn serve(repo: Repo, port: u16) -> Result<(), ServeError> {
    let token = CsrfToken::generate().map_err(ServeError::Random)?;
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
    axum::serve(listener, router(repo, port, token))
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
