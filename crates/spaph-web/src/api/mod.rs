//! JSON API routes under /api/v1.

use super::auth::require_auth;
use super::events;
use super::{WebState, bad_request, conflict, internal, not_found, ok, ok_status};
use axum::{
    Json, Router,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::StatusCode,
    middleware::from_fn,
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

mod audio;
mod backing;
mod devices;
mod favorites;
mod midi;
mod plugins;
mod presets;
mod scenes;
mod sessions;
mod system;
mod transport;
mod views;

use self::audio::*;
use self::backing::*;
use self::devices::*;
use self::favorites::*;
use self::midi::*;
use self::plugins::*;
use self::presets::*;
use self::scenes::*;
use self::sessions::*;
use self::system::post_system_restart;
use self::transport::*;
use self::views::{backing_view_json, meters_json, status_json, transport_view_json};

/// Run a fallible operation on the console thread from a Tokio worker,
/// preserving the operation's own error type.
async fn on_console_typed<T, E, F>(f: F) -> std::result::Result<T, E>
where
    T: Send + 'static,
    E: From<String> + Send + 'static,
    F: FnOnce() -> std::result::Result<T, E> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        crate::console()
            .run(Box::new(move || {
                let _ = tx.send(f());
            }))
            .map_err(E::from)?;
        rx.recv()
            .map_err(|_| E::from("console thread stopped before running the command".to_string()))?
    })
    .await
    {
        Ok(result) => result,
        Err(e) => Err(E::from(format!("console task failed: {}", e))),
    }
}

/// Run a fallible operation on the console thread from a Tokio worker.
async fn on_console<T, F>(f: F) -> std::result::Result<T, spaph_app::AppError>
where
    T: Send + 'static,
    F: FnOnce() -> spaph_app::AppResult<T> + Send + 'static,
{
    on_console_typed(f).await
}

/// `(path, class_id, name)` fields of a plugin-index entry.
fn index_entry_fields(entry: &Value) -> (String, Option<String>, String) {
    let path = entry
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let class_id = entry
        .get("class_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let name = entry
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    (path, class_id, name)
}

/// Response for a console-thread mutation that reports the new status.
fn console_status_response(result: spaph_app::AppResult<()>) -> impl IntoResponse {
    match result {
        Ok(()) => {
            let status = status_json();
            events::status_changed(status.clone());
            ok_status(status)
        }
        Err(e) => app_error(e),
    }
}

pub(super) fn spawn_meter_events() {
    tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(50));
        let mut was_empty = true;
        let mut tick_count: u64 = 0;
        let mut prev_backing_state = String::new();
        let mut prev_backing_file: Option<String> = None;
        let mut prev_transport: Option<(String, f64, i32, i32)> = None;
        loop {
            tick.tick().await;
            if !events::has_listeners() {
                continue;
            }
            tick_count += 1;
            let backing = spaph_app::backing_status();
            if backing.state == "Playing" && tick_count.is_multiple_of(5) {
                events::backing_changed(backing_view_json(&backing));
            }
            if prev_backing_state == "Playing" && backing.state != "Playing" {
                events::backing_changed(backing_view_json(&backing));
            }
            // Catch server-side unloads/reloads that bypass the API
            // endpoints above (console/OSC session or scene changes):
            // clients cache the loaded file and must not keep trusting it.
            if prev_backing_file.is_some() && backing.file != prev_backing_file {
                events::backing_changed(backing_view_json(&backing));
            }
            prev_backing_file = backing.file.clone();
            prev_backing_state = backing.state.clone();
            // Host transport: push state changes made from the console, OSC
            // or scripts (the API handlers emit on their own), and periodic
            // position updates while playing, like the backing track above.
            let transport = spaph_app::transport_status();
            if transport.state == "Playing" && tick_count.is_multiple_of(5) {
                events::transport_changed(transport_view_json(&transport));
            }
            // State, tempo or time-signature changes from the
            // console/OSC/scripts (a bpm change while stopped emits
            // nothing from the handlers).
            if let Some((prev_state, prev_bpm, prev_num, prev_den)) = &prev_transport
                && (*prev_state != transport.state
                    || *prev_bpm != transport.bpm
                    || *prev_num != transport.time_signature_numerator
                    || *prev_den != transport.time_signature_denominator)
            {
                events::transport_changed(transport_view_json(&transport));
            }
            prev_transport = Some((
                transport.state.clone(),
                transport.bpm,
                transport.time_signature_numerator,
                transport.time_signature_denominator,
            ));
            let data = meters_json();
            let empty = data.as_object().is_none_or(|m| m.is_empty());
            if empty && was_empty {
                continue;
            }
            was_empty = empty;
            events::meters(data);
        }
    });
}

fn app_error(e: spaph_app::AppError) -> (StatusCode, Json<Value>) {
    use spaph_app::AppError;
    match e {
        AppError::NotFound(m) => not_found(m),
        AppError::Conflict(m) => conflict(m),
        AppError::Invalid(m) => bad_request(m),
        AppError::Internal(m) => internal(m),
    }
}

async fn ws_events(ws: WebSocketUpgrade, State(state): State<WebState>) -> impl IntoResponse {
    ws.on_upgrade(|socket| handle_ws(socket, state))
}

async fn handle_ws(mut socket: WebSocket, state: WebState) {
    let mut rx = state.events.subscribe();
    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Ok(v) => { if socket.send(Message::Text(v.to_string().into())).await.is_err() { break; } }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            inbound = socket.recv() => {
                match inbound {
                    Some(Ok(Message::Close(_))) | None => break,
                    _ => {}
                }
            }
        }
    }
}

/// Protected API routes, with the session guard applied.
pub(super) fn protected_routes() -> Router<WebState> {
    Router::new()
        .route("/plugins/available", get(list_available))
        .route("/plugins/scan", post(scan_plugins))
        .route("/plugins/loaded", get(list_loaded))
        .route("/plugins/load", post(load_plugin))
        .route("/plugins/{id}", delete(unload_plugin))
        .route("/plugins/{id}/gain", put(put_plugin_gain))
        .route("/plugins/{id}/editor", post(post_plugin_editor))
        .route("/vnc/ws", get(crate::vnc::ws_vnc))
        .route(
            "/plugins/{id}/preset-files",
            get(list_preset_files).post(capture_preset),
        )
        .route("/plugins/{id}/preset-files/load", post(load_preset_file))
        .route(
            "/plugins/{id}/audio/output",
            put(arm_audio).delete(disarm_audio),
        )
        .route("/audio/links", post(connect_audio_link))
        .route("/audio/links/{target}", delete(disconnect_audio_link))
        .route("/plugins/{id}/midi", get(list_plugin_midi))
        .route(
            "/plugins/{id}/midi/{bus}",
            put(put_plugin_midi).delete(delete_plugin_midi),
        )
        .route("/favorites", get(get_favorites).post(add_favorite))
        .route("/favorites/{plugin_id}", delete(remove_favorite))
        .route("/midi/inputs", get(midi_inputs))
        .route("/midi/bindings", get(list_midi_bindings))
        .route("/midi/bindings/{bus}", put(bind_midi).delete(unbind_midi))
        .route("/audio/outputs", get(audio_outputs))
        .route("/audio/backends", get(audio_backends))
        .route("/defaults", get(get_defaults).put(put_defaults))
        .route("/kinds", get(list_kinds))
        .route("/scripts", get(list_scripts))
        .route("/scenes", get(list_scenes))
        .route("/scenes/end", post(end_scene))
        .route("/scenes/{id}", get(get_scene))
        .route("/scenes/{id}/start", post(start_scene))
        .route("/scenes/{id}/entries/{idx}/open", post(open_scene_entry))
        .route("/sessions", get(list_sessions))
        .route("/sessions/save", post(save_session))
        .route("/sessions/{id}/load", post(load_session))
        .route("/rigs", get(list_rigs).post(save_rig))
        .route("/rigs/{id}", delete(delete_rig))
        .route("/rigs/{id}/apply", post(apply_rig))
        .route("/backing", get(get_backing))
        .route("/backing/tracks", get(list_backing_tracks))
        .route("/backing/load", post(post_backing_load))
        .route("/backing/play", post(post_backing_play))
        .route("/backing/pause", post(post_backing_pause))
        .route("/backing/stop", post(post_backing_stop))
        .route("/backing/begin", post(post_backing_begin))
        .route("/backing/seek", post(post_backing_seek))
        .route("/backing/gain", post(post_backing_gain))
        .route("/backing/unload", post(post_backing_unload))
        .route("/transport", get(get_transport))
        .route("/transport/play", post(post_transport_play))
        .route("/transport/pause", post(post_transport_pause))
        .route("/transport/stop", post(post_transport_stop))
        .route("/transport/bpm", post(post_transport_bpm))
        .route("/transport/time", post(post_transport_time))
        .route("/status", get(get_status))
        .route("/system/restart", post(post_system_restart))
        .route("/events", get(ws_events))
        .layer(from_fn(require_auth))
}
