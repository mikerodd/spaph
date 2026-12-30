//! Web adapter for spaph: HTTP/JSON API, WebSocket events, static UI and auth.

mod api;
mod assets;
mod auth;
mod events;
mod gig;
mod vnc;

use axum::{Json, Router, http::StatusCode, middleware::from_fn, routing::post};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use tokio::sync::broadcast;

/// A unit of work that must run on the spaph console thread.
pub type ConsoleJob = Box<dyn FnOnce() + Send + 'static>;

/// Operations the web adapter needs from the console host.
///
/// Implemented by `spaph-cli`, which owns the console thread, editor windows and
/// script runner. The web crate never depends on the CLI.
pub trait WebConsole: Send + Sync + 'static {
    /// Queue `job` on the console thread and wait until it starts. The job itself
    /// reports its result through a channel created by the caller.
    fn run(&self, job: ConsoleJob) -> Result<(), String>;
    /// Close a plugin editor window.
    fn close_editor(&self, id: u32);
    /// Apply an editor effect returned by the application layer.
    fn apply_editor(&self, action: spaph_app::EditorAction);
    /// Open or close a plugin editor window on the console thread.
    fn show_editor(&self, id: u32, open: bool) -> Result<(), String>;
    /// Service open editor windows once.
    fn pump_editors(&self);
    /// Load a catalog session entry and finish its bookkeeping.
    fn load_session(&self, entry: spaph_app::SessionEntry) -> spaph_app::AppResult<()>;
    /// Apply a rig script, restoring the rig snapshot on failure.
    fn apply_rig(&self, rig: spaph_app::ScriptInfo) -> spaph_app::AppResult<()>;
    /// Ask the console thread to restart the process (supervised: exit code 75
    /// so the launcher relaunches spaph). Blocks until the console thread has
    /// executed the request — call from blocking context, not an async worker.
    fn request_restart(&self) -> Result<(), String>;
}

static CONSOLE: OnceLock<Arc<dyn WebConsole>> = OnceLock::new();

pub(crate) fn console() -> Arc<dyn WebConsole> {
    CONSOLE
        .get()
        .expect("web console host is initialized by spawn")
        .clone()
}

#[derive(Clone)]
pub struct WebState {
    pub events: broadcast::Sender<Value>,
}

fn ok(data: Value) -> (StatusCode, Json<Value>) {
    (StatusCode::OK, Json(json!({"ok": true, "data": data})))
}

/// Report a successful state change and notify WebSocket clients.
fn ok_status(status: Value) -> (StatusCode, Json<Value>) {
    events::status_changed(status.clone());
    ok(status)
}

fn err(status: StatusCode, code: &str, msg: impl ToString) -> (StatusCode, Json<Value>) {
    (
        status,
        Json(json!({"ok": false, "error": {"code": code, "message": msg.to_string()}})),
    )
}

fn internal<E: ToString>(e: E) -> (StatusCode, Json<Value>) {
    err(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL", e)
}
fn bad_request<E: ToString>(e: E) -> (StatusCode, Json<Value>) {
    err(StatusCode::BAD_REQUEST, "BAD_REQUEST", e)
}
fn not_found<E: ToString>(e: E) -> (StatusCode, Json<Value>) {
    err(StatusCode::NOT_FOUND, "NOT_FOUND", e)
}
fn conflict<E: ToString>(e: E) -> (StatusCode, Json<Value>) {
    err(StatusCode::CONFLICT, "CONFLICT", e)
}

/// Entry documents must revalidate: browser and home-screen-shortcut caches
/// otherwise pin a stale shell (index + shell.js) across updates.
async fn no_cache_entry(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req.uri().path().to_string();
    let mut response = next.run(req).await;
    if matches!(path.as_str(), "/" | "/index.html" | "/shell.js") {
        response.headers_mut().insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-cache"),
        );
    }
    response
}

/// Bind the web listener, retrying briefly on `AddrInUse`.
///
/// A restart relaunches spaph immediately after the old process exits;
/// its accepted sockets can still be in TIME_WAIT (notably on Windows),
/// so the first bind attempts can fail even though the port is about to
/// free up. Without the retry the web thread simply exits and the
/// restarted instance runs without a web UI. Other errors (e.g.
/// permission) are returned immediately.
async fn bind_with_retry(addr: SocketAddr, port: u16) -> std::io::Result<tokio::net::TcpListener> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut warned = false;
    loop {
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => return Ok(listener),
            Err(e)
                if e.kind() == std::io::ErrorKind::AddrInUse
                    && tokio::time::Instant::now() < deadline =>
            {
                // First failure at warn so a lingering port is visible at
                // the default log level; later retries stay debug.
                if warned {
                    tracing::debug!("web: port {} unavailable ({}); retrying", port, e);
                } else {
                    warned = true;
                    tracing::warn!(
                        "web: port {} unavailable ({}); retrying for up to 60s",
                        port,
                        e
                    );
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

async fn serve(port: u16) -> std::io::Result<()> {
    let state = WebState {
        events: events::sender(),
    };
    let web = assets::web_dir();
    if !web.is_dir() {
        eprintln!("warning: web client directory not found: {}", web.display());
    }
    let protected = api::protected_routes();
    let api = Router::new()
        .route("/pair", post(auth::pair))
        .merge(protected)
        .layer(from_fn(auth::origin_guard));
    let app = Router::new()
        .nest("/api/v1", api)
        .with_state(state)
        .fallback_service(
            tower_http::services::ServeDir::new(web).append_index_html_on_directories(true),
        )
        .layer(from_fn(no_cache_entry));
    let app = auth::cors_layer(app);

    api::spawn_meter_events();
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = bind_with_retry(addr, port).await?;
    axum::serve(listener, app).await
}

/// Start the web server in its own runtime thread.
pub fn spawn(port: u16, console: Arc<dyn WebConsole>) {
    let _ = CONSOLE.set(console);
    auth::announce(port);
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Runtime::new() {
            Ok(rt) => rt,
            Err(e) => {
                eprintln!("web server error: {}", e);
                return;
            }
        };
        if let Err(e) = rt.block_on(serve(port)) {
            eprintln!("web server error on port {}: {}", port, e);
        }
    });
}
