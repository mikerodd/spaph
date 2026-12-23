//! Embedded web server: JSON API, static UI assets, and session auth.

mod api;
mod assets;
mod auth;

use axum::{Json, Router, http::StatusCode, middleware::from_fn, routing::post};
use serde_json::{Value, json};
use std::{net::SocketAddr, sync::OnceLock};
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct WebState {
    pub events: broadcast::Sender<Value>,
}

fn events() -> &'static broadcast::Sender<Value> {
    static TX: OnceLock<broadcast::Sender<Value>> = OnceLock::new();
    TX.get_or_init(|| broadcast::channel(256).0)
}

pub fn emit_event(kind: &str, data: Value) {
    let _ = events().send(json!({"type": kind, "data": data}));
}

/// Whether at least one WebSocket client is subscribed to events.
pub(crate) fn has_event_listeners() -> bool {
    events().receiver_count() > 0
}

fn ok(data: Value) -> (StatusCode, Json<Value>) {
    (StatusCode::OK, Json(json!({"ok": true, "data": data})))
}

/// Report a successful state change and notify WebSocket clients.
fn ok_status(status: Value) -> (StatusCode, Json<Value>) {
    emit_event("status.changed", status.clone());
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

pub async fn serve(port: u16) -> std::io::Result<()> {
    let state = WebState {
        events: events().clone(),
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
        );
    let app = auth::cors_layer(app);

    api::spawn_meter_events();
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await
}

pub fn spawn(port: u16) {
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
