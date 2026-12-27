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

fn midi_route_json(c: &spaph_app::MidiRouteView) -> Value {
    json!({
        "bus": c.port,
        "device": c.device,
        "channel": c.channel,
        "note_min": c.note_range.map(|r| r.0),
        "note_max": c.note_range.map(|r| r.1),
        "transpose": c.transpose,
        "event_filter": c.event_filter,
    })
}

fn plugin_json(p: &spaph_app::PluginView) -> Value {
    let midi = p
        .midi_connections
        .iter()
        .map(midi_route_json)
        .collect::<Vec<_>>();
    json!({
        "id": p.id,
        "plugin_id": p.plugin_id,
        "name": p.name,
        "alias": p.alias,
        "format": p.format,
        "gain": p.gain,
        "input_from": p.input_from,
        "audio_armed": p.audio_armed,
        "audio_output": p.audio_output,
        "midi_connections": midi,
    })
}

/// Current level-meter readings, keyed by plugin id, plus the backing track under "backing".
fn meters_json() -> Value {
    let mut out = serde_json::Map::new();
    for m in spaph_app::meter_snapshot() {
        out.insert(
            m.id.to_string(),
            json!({ "rms": m.rms, "peak": m.peak, "clip": m.clip }),
        );
    }
    let b = spaph_app::backing_meter();
    out.insert(
        "backing".to_string(),
        json!({ "rms": b.rms, "peak": b.peak, "clip": b.clip }),
    );
    Value::Object(out)
}

fn backing_view_json(v: &spaph_app::BackingStatusView) -> Value {
    json!({
        "file": v.file,
        "state": v.state,
        "position_secs": v.position_secs,
        "duration_secs": v.duration_secs,
        "volume_db": v.volume_db,
        "dir_configured": v.dir_configured,
    })
}

fn backing_json() -> Value {
    backing_view_json(&spaph_app::backing_status())
}

/// Push meter readings over the event WebSocket while a client is listening.
/// Backing-track snapshots ride the same tick: a few times a second while
/// playing (for the position display) and once when playback ends.
pub(super) fn spawn_meter_events() {
    tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(50));
        let mut was_empty = true;
        let mut tick_count: u64 = 0;
        let mut prev_backing_state = String::new();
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
            prev_backing_state = backing.state.clone();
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

async fn list_loaded() -> impl IntoResponse {
    let out: Vec<Value> = spaph_app::armed_plugin_views()
        .iter()
        .map(plugin_json)
        .collect();
    ok(json!(out))
}

#[derive(Deserialize, Default)]
struct AvailableQuery {
    q: Option<String>,
    favorite: Option<String>,
}

fn is_fav(favs: &[Value], web_id: &str, path: &str, class_id: Option<&str>) -> bool {
    favs.iter().any(|f| {
        if let Some(fid) = f.get("plugin_id").and_then(|v| v.as_str()) {
            return fid == web_id;
        }
        f.get("path").and_then(|v| v.as_str()) == Some(path)
            && f.get("class_id").and_then(|v| v.as_str()) == class_id
    })
}

async fn list_available(Query(q): Query<AvailableQuery>) -> impl IntoResponse {
    let entries = spaph_app::read_plugin_index();
    let favs = spaph_app::load_favorites();
    let ql = q.q.unwrap_or_default().to_lowercase();
    let fav_only = q
        .favorite
        .as_deref()
        .map(|s| s == "1" || s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let mut out = Vec::new();
    for e in entries {
        let web_id = e.get("web_id").and_then(|v| v.as_str()).unwrap_or("");
        let path = e.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let class_id = e.get("class_id").and_then(|v| v.as_str());
        let name = e.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let bundle = e.get("bundle_name").and_then(|v| v.as_str()).unwrap_or("");
        let format = e.get("format").and_then(|v| v.as_str()).unwrap_or("");
        let favorite = is_fav(&favs, web_id, path, class_id);
        if fav_only && !favorite {
            continue;
        }
        if !ql.is_empty() {
            let hay = format!("{} {} {}", name, bundle, format).to_lowercase();
            if !hay.contains(&ql) {
                continue;
            }
        }
        out.push(json!({
            "plugin_id": web_id,
            "name": name,
            "format": format,
            "bundle_name": bundle,
            "class_id": class_id,
            "favorite": favorite,
        }));
    }
    ok(json!(out))
}

#[derive(Deserialize)]
struct LoadReq {
    plugin_id: String,
    alias: Option<String>,
    #[serde(default)]
    auto_connect: bool,
}

async fn load_plugin(Json(req): Json<LoadReq>) -> impl IntoResponse {
    let Some(entry) = spaph_app::find_index_entry_by_web_id(&req.plugin_id) else {
        return not_found(format!("unknown plugin_id: {}", req.plugin_id));
    };
    let path = entry
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let class_id = entry
        .get("class_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let requested_id = req.plugin_id.clone();
    let alias = req.alias.clone();
    let auto_connect = req.auto_connect;
    // Load on the console thread, exactly like `plugin load`, so the instance and its later
    // editor window share the thread they expect.
    let result = on_console(move || {
        let info = spaph_app::load_plugin(
            std::path::Path::new(&path),
            class_id.as_deref(),
            alias.as_deref(),
        )?;
        // Auto-connect is opt-in from the web client (checkbox in the Plugins tab).
        let connections = if auto_connect {
            Some(spaph_app::connect_auto(info.id))
        } else {
            None
        };
        crate::console().apply_editor(info.editor);
        crate::console().pump_editors();
        let view = spaph_app::plugin_view(info.id)
            .ok_or_else(|| "loaded plugin was not registered".to_string())?;
        let mut obj = plugin_json(&view);
        // ensure exact plugin_id from request
        if let Value::Object(ref mut m) = obj {
            m.insert("plugin_id".into(), Value::String(requested_id));
        }
        let auto = connections.map(|c| {
            let warnings: Vec<String> = c
                .diagnostics
                .into_iter()
                .map(|(message, _failed)| message)
                .collect();
            json!({ "lines": c.lines, "warnings": warnings })
        });
        Ok((obj, auto))
    })
    .await;
    match result {
        Ok((obj, auto)) => {
            events::plugin_loaded(&obj);
            events::status_changed(status_json());
            let mut data = json!({ "plugin": obj });
            if let Some(auto) = auto {
                data["auto_connect"] = auto;
            }
            ok(data)
        }
        Err(e) => app_error(e),
    }
}

async fn unload_plugin(Path(id): Path<u32>) -> impl IntoResponse {
    // Use the same teardown path as `plugin unload`: stop its MIDI connection,
    // detach it from the audio graph, drop its links, and then remove it. This also
    // closes its editor on the console thread that owns the window.
    match on_console(move || {
        if !spaph_app::has_plugin(id) {
            return Err(spaph_app::AppError::not_found(format!(
                "unknown plugin id: {id}"
            )));
        }
        // Mirror console `plugin unload`: in scene mode the instance is
        // parked in the pool, not destroyed.
        let pooled = if spaph_app::scene().is_active() {
            let parked = spaph_app::move_to_pool(id);
            crate::console().close_editor(id);
            parked
        } else {
            crate::console().close_editor(id);
            spaph_app::unload_plugin(id)?;
            false
        };
        Ok(pooled)
    })
    .await
    {
        Ok(pooled) => {
            events::plugin_unloaded(id);
            events::status_changed(status_json());
            ok(json!({"id": id, "unloaded": true, "pooled": pooled}))
        }
        Err(e) => app_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GainReq {
    gain: f32,
}

async fn put_plugin_gain(Path(id): Path<u32>, Json(req): Json<GainReq>) -> impl IntoResponse {
    if !req.gain.is_finite() || req.gain < 0.0 {
        return bad_request("gain must be a finite non-negative number");
    }
    if !spaph_app::has_plugin(id) {
        return not_found(format!("unknown plugin id: {}", id));
    }
    let gain = req.gain;
    match on_console(move || {
        spaph_app::set_plugin_gain(id, gain)?;
        spaph_app::plugin_view(id)
            .map(|p| plugin_json(&p))
            .ok_or_else(|| spaph_app::AppError::not_found(format!("unknown plugin id: {}", id)))
    })
    .await
    {
        Ok(view) => {
            events::plugin_changed(view.clone());
            ok(view)
        }
        Err(e) => app_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditorReq {
    open: bool,
}

/// Show or hide a plugin's editor window (Engines view). Opening creates
/// the editor lazily, exactly like `plugin show` on the console.
async fn post_plugin_editor(Path(id): Path<u32>, Json(req): Json<EditorReq>) -> impl IntoResponse {
    if !spaph_app::has_plugin(id) {
        return not_found(format!("unknown plugin id: {id}"));
    }
    let open = req.open;
    match on_console_typed::<Value, String, _>(move || {
        crate::console().show_editor(id, open)?;
        spaph_app::plugin_view(id)
            .map(|p| plugin_json(&p))
            .ok_or_else(|| format!("unknown plugin id: {id}"))
    })
    .await
    {
        Ok(view) => {
            events::plugin_changed(view.clone());
            ok(json!({ "plugin": view, "open": open }))
        }
        Err(e) => internal(e),
    }
}

fn preset_json(p: &spaph_app::PresetEntry) -> Value {
    json!({ "id": p.id, "name": p.name })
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

async fn list_preset_files(Path(id): Path<u32>) -> Response {
    tracing::info!("preset-files: request for plugin #{}", id);
    match spaph_app::list_plugin_presets(id) {
        Ok(items) => {
            tracing::info!(
                "preset-files: plugin #{} -> {} librar{} preset(s)",
                id,
                items.len(),
                if items.len() == 1 { "y" } else { "ies" }
            );
            let library: Vec<Value> = items.iter().map(preset_json).collect();
            let session = spaph_app::session_plugin_preset(id).map(|p| preset_json(&p));
            ok(json!({ "session": session, "library": library })).into_response()
        }
        Err(e) => app_error(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapturePresetReq {
    name: String,
}

async fn capture_preset(Path(id): Path<u32>, Json(req): Json<CapturePresetReq>) -> Response {
    let name = req.name;
    match on_console_typed(move || spaph_app::capture_plugin_preset(id, &name)).await {
        Ok(entry) => ok(json!({ "preset": preset_json(&entry) })).into_response(),
        Err(e) => app_error(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoadPresetReq {
    preset_id: String,
}

async fn load_preset_file(Path(id): Path<u32>, Json(req): Json<LoadPresetReq>) -> Response {
    let preset_id = req.preset_id;
    match on_console_typed(move || spaph_app::load_plugin_preset(id, &preset_id)).await {
        Ok(loaded) => ok(json!({
            "loaded": preset_json(&loaded.entry),
            "source": loaded.source.as_str(),
        }))
        .into_response(),
        Err(e) => app_error(e).into_response(),
    }
}

// ---- audio routing ---------------------------------------------------------

async fn arm_audio(Path(id): Path<u32>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::connect_plugin_to_audio(id)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

async fn disarm_audio(Path(id): Path<u32>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::disconnect_plugin_from_audio(id)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AudioLinkReq {
    source: u32,
    target: u32,
}

async fn connect_audio_link(Json(req): Json<AudioLinkReq>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::connect_plugins(req.source, req.target)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

async fn disconnect_audio_link(Path(target): Path<u32>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::disconnect_plugin(target)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

// ---- MIDI routing ----------------------------------------------------------

async fn list_plugin_midi(Path(id): Path<u32>) -> impl IntoResponse {
    match spaph_app::plugin_view(id) {
        Some(view) => ok(json!(
            view.midi_connections
                .iter()
                .map(midi_route_json)
                .collect::<Vec<_>>()
        )),
        None => not_found(format!("no plugin with id {}", id)),
    }
}

fn parse_event_filter(value: Option<&str>) -> Result<spaph_types::MidiEventFilter, String> {
    match value.unwrap_or("all").to_ascii_lowercase().as_str() {
        "all" => Ok(spaph_types::MidiEventFilter::All),
        "notes" | "nocc" => Ok(spaph_types::MidiEventFilter::NotesOnly),
        "cc" => Ok(spaph_types::MidiEventFilter::CcOnly),
        other => Err(format!("unknown event filter '{}' (all, notes, cc)", other)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MidiRouteReq {
    channel: Option<u8>,
    note_min: Option<u8>,
    note_max: Option<u8>,
    event_filter: Option<String>,
    transpose: Option<i8>,
}

async fn put_plugin_midi(
    Path((id, bus)): Path<(u32, String)>,
    Json(req): Json<MidiRouteReq>,
) -> Response {
    let note_range = match (req.note_min, req.note_max) {
        (None, None) => None,
        (Some(a), Some(b)) if a <= b && b <= 127 => Some((a, b)),
        _ => {
            return bad_request("note_min and note_max must both be 0..=127 with min <= max")
                .into_response();
        }
    };
    if let Some(ch) = req.channel
        && !(1..=16).contains(&ch)
    {
        return bad_request("channel must be 1..=16").into_response();
    }
    let event_filter = match parse_event_filter(req.event_filter.as_deref()) {
        Ok(f) => f,
        Err(e) => return bad_request(e).into_response(),
    };
    let channel = req.channel;
    let transpose = req.transpose;
    match on_console(move || {
        let report =
            spaph_app::replace_midi_route(bus, id, channel, note_range, event_filter, transpose);
        if let Some(error) = report.error {
            return Err(error);
        }
        Ok((status_json(), report.warning))
    })
    .await
    {
        Ok((status, warning)) => {
            events::status_changed(status.clone());
            ok(json!({ "status": status, "warning": warning })).into_response()
        }
        Err(e) => app_error(e).into_response(),
    }
}

#[derive(Deserialize)]
struct MidiRouteQuery {
    channel: Option<u8>,
}

async fn delete_plugin_midi(
    Path((id, bus)): Path<(u32, String)>,
    Query(query): Query<MidiRouteQuery>,
) -> Response {
    if let Some(ch) = query.channel
        && !(1..=16).contains(&ch)
    {
        return bad_request("channel must be 1..=16").into_response();
    }
    let channel = query.channel;
    match on_console(move || spaph_app::disconnect_midi_route(&bus, id, channel)).await {
        Ok(()) => ok_status(status_json()).into_response(),
        Err(e) => app_error(e).into_response(),
    }
}

async fn get_favorites() -> impl IntoResponse {
    let favs = spaph_app::load_favorites();
    let index = spaph_app::read_plugin_index();
    let out: Vec<Value> = favs
        .iter()
        .map(|f| {
            let path = f.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let class_id = f.get("class_id").and_then(|v| v.as_str());
            let plugin_id = f
                .get("plugin_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| {
                    index
                        .iter()
                        .find(|e| {
                            e.get("path").and_then(|v| v.as_str()) == Some(path)
                                && e.get("class_id").and_then(|v| v.as_str()) == class_id
                        })
                        .and_then(|e| {
                            e.get("web_id")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string())
                        })
                })
                .unwrap_or_else(|| spaph_app::web_plugin_id(path, class_id));
            let name = f
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| {
                    index
                        .iter()
                        .find(|e| e.get("web_id").and_then(|v| v.as_str()) == Some(&plugin_id))
                        .and_then(|e| {
                            e.get("name")
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_string())
                        })
                })
                .unwrap_or_default();
            json!({"plugin_id": plugin_id, "name": name})
        })
        .collect();
    ok(json!(out))
}

#[derive(Deserialize)]
struct FavReq {
    plugin_id: String,
}

async fn add_favorite(Json(req): Json<FavReq>) -> impl IntoResponse {
    let Some(entry) = spaph_app::find_index_entry_by_web_id(&req.plugin_id) else {
        return not_found(format!("unknown plugin_id: {}", req.plugin_id));
    };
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
    let mut favs = spaph_app::load_favorites();
    let exists = favs.iter().any(|f| {
        f.get("plugin_id").and_then(|v| v.as_str()) == Some(&req.plugin_id)
            || (f.get("path").and_then(|v| v.as_str()) == Some(&path)
                && f.get("class_id").and_then(|v| v.as_str()) == class_id.as_deref())
    });
    if !exists {
        favs.push(
            json!({"plugin_id": req.plugin_id, "path": path, "class_id": class_id, "name": name}),
        );
        if let Err(e) = spaph_app::save_favorites(&favs) {
            return internal(e);
        }
    }
    ok(json!({"favorite": {"plugin_id": req.plugin_id}}))
}

async fn remove_favorite(Path(plugin_id): Path<String>) -> impl IntoResponse {
    let mut favs = spaph_app::load_favorites();
    let before = favs.len();
    favs.retain(|f| {
        let fid = f.get("plugin_id").and_then(|v| v.as_str());
        if let Some(fid) = fid {
            return fid != plugin_id;
        }
        // fallback old entry: compare by resolved id
        let path = f.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let class_id = f.get("class_id").and_then(|v| v.as_str());
        spaph_app::web_plugin_id(path, class_id) != plugin_id
    });
    if favs.len() != before
        && let Err(e) = spaph_app::save_favorites(&favs)
    {
        return internal(e);
    }
    ok(json!({"plugin_id": plugin_id, "removed": favs.len() != before}))
}

async fn midi_inputs() -> impl IntoResponse {
    match spaph_app::midi_input_ports() {
        Ok(ports) => ok(json!(ports)),
        Err(e) => app_error(e),
    }
}

async fn audio_outputs() -> impl IntoResponse {
    match spaph_app::audio_outputs() {
        Ok(devices) => ok(json!(devices)),
        Err(e) => app_error(e),
    }
}

/// Compiled-in audio backends plus the startup-only stream settings.
async fn audio_backends() -> impl IntoResponse {
    let settings = spaph_app::audio_settings();
    let backends: Vec<Value> = settings
        .backends
        .into_iter()
        .map(|b| json!({"name": b.name, "available": b.available, "in_use": b.in_use}))
        .collect();
    ok(json!({
        "backends": backends,
        "sample_rate": settings.sample_rate,
        "buffer_size": settings.buffer_size,
        "output": settings.output,
    }))
}

async fn list_midi_bindings() -> impl IntoResponse {
    let bindings: Vec<Value> = spaph_app::midi_bindings()
        .into_iter()
        .map(|b| json!({"bus": b.bus, "device": b.device}))
        .collect();
    ok(json!(bindings))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MidiBindReq {
    device: String,
}

async fn bind_midi(Path(bus): Path<String>, Json(req): Json<MidiBindReq>) -> impl IntoResponse {
    match on_console(move || spaph_app::bind_midi_bus(&bus, &req.device)).await {
        Ok(()) => {
            let status = status_json();
            events::status_changed(status.clone());
            ok_status(status)
        }
        Err(e) => app_error(e),
    }
}

async fn unbind_midi(Path(bus): Path<String>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::unbind_midi_bus(&bus);
        Ok(())
    })
    .await
    {
        Ok(()) => {
            let status = status_json();
            events::status_changed(status.clone());
            ok_status(status)
        }
        Err(e) => app_error(e),
    }
}

async fn get_defaults() -> impl IntoResponse {
    let d = spaph_app::defaults();
    ok(json!({ "audio_output": d.audio_output }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultsReq {
    audio_output: Option<String>,
}

async fn put_defaults(Json(req): Json<DefaultsReq>) -> impl IntoResponse {
    // Apply an audio-output change at runtime: resolve the device name to an index and switch
    // the stream (set_output_device restarts it). The live index is owned by spaph_audio, so
    // future `audio connect <id>` calls use the new default.
    let old_audio = spaph_app::defaults().audio_output;
    if req.audio_output != old_audio
        && let Err(e) = spaph_app::set_audio_output(req.audio_output.as_deref())
    {
        return app_error(e);
    }
    // Only audio_output may be changed via API.
    let data = match spaph_app::set_defaults(req.audio_output) {
        Ok(d) => json!({ "audio_output": d.audio_output }),
        Err(e) => return app_error(e),
    };
    events::defaults_changed(data.clone());
    events::status_changed(status_json());
    ok(data)
}

#[derive(Deserialize, Default)]
struct ScriptsQuery {
    kind: Option<String>,
}

fn script_json(script: &spaph_app::ScriptInfo) -> Value {
    json!({
        "id": script.id,
        "name": script.name,
        "description": script.description,
        "kind": script.kind.as_str(),
        "params": script.params.iter().map(|p| json!({
            "name": p.name,
            "default": p.default,
        })).collect::<Vec<_>>(),
        "error": script.error,
    })
}

fn entry_json(entry: &spaph_app::SceneEntry) -> Value {
    json!({
        "name": entry.display_name(),
        "notes": entry.notes,
        "status": entry.status,
        "session_id": entry.session.as_ref().map(|s| s.id.clone()),
        "session_exists": entry.session.as_ref().map(|s| s.exists),
        "play_along": entry.play_along.iter().map(|f| json!({
            "file": f,
            "exists": spaph_app::backing_track_exists(f),
        })).collect::<Vec<_>>(),
        "sheet": entry.sheet.is_some(),
        "sheet_exists": entry.sheet.as_ref().map(|s| s.exists),
        "error": entry.error,
    })
}

fn scene_json(scene: &spaph_app::SceneInfo) -> Value {
    json!({
        "id": scene.id,
        "name": scene.name,
        "description": scene.description,
        "entries": scene.entries.iter().map(entry_json).collect::<Vec<_>>(),
        "error": scene.error,
    })
}

async fn list_kinds() -> impl IntoResponse {
    let scripts = spaph_app::script_catalog();
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for script in &scripts {
        *counts.entry(script.kind.as_str().to_string()).or_default() += 1;
    }
    let rank = |kind: &str| match kind {
        "rig" => 0,
        "session" => 1,
        "startup" => 2,
        "generic" => 3,
        "invalid" => 5,
        _ => 4,
    };
    let mut kinds: Vec<(String, usize)> = counts.into_iter().collect();
    kinds.sort_by_key(|(kind, _)| (rank(kind), kind.clone()));
    let out: Vec<Value> = kinds
        .into_iter()
        .map(|(id, count)| {
            json!({
                "id": id,
                "label": spaph_app::kind_label(&id),
                "count": count,
            })
        })
        .collect();
    ok(json!(out))
}

async fn list_scripts(Query(query): Query<ScriptsQuery>) -> impl IntoResponse {
    let scripts = spaph_app::script_catalog();
    let filtered: Vec<&spaph_app::ScriptInfo> = match query.kind.as_deref() {
        Some(kind) => scripts
            .iter()
            .filter(|s| s.kind.as_str().eq_ignore_ascii_case(kind))
            .collect(),
        None => scripts.iter().collect(),
    };
    ok(json!(
        filtered.iter().map(|s| script_json(s)).collect::<Vec<_>>()
    ))
}

async fn list_scenes() -> impl IntoResponse {
    let scenes = spaph_app::scene_catalog();
    ok(json!(scenes.iter().map(scene_json).collect::<Vec<_>>()))
}

fn session_entry_json(session: &spaph_app::SessionEntry) -> Value {
    json!({
        "id": session.id,
        "name": session.name,
        "exists": session.exists,
        "scenes": session.scenes,
        "loadable": session.loadable,
        "reason": session.reason,
    })
}

fn status_json() -> Value {
    let perf = spaph_app::performance();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "rig": perf.rig().as_ref().map(script_json),
        "scene": perf.scene().as_ref().map(scene_json),
        "session": perf.session().as_ref().map(session_entry_json),
        "audio_output": spaph_app::audio_output_name(),
        "midi_bindings": spaph_app::midi_bindings().iter().map(|b| json!({
            "bus": b.bus,
            "device": b.device,
        })).collect::<Vec<_>>(),
    })
}

async fn get_scene(Path(id): Path<String>) -> impl IntoResponse {
    match spaph_app::scene_by_id(&id) {
        Some(scene) => ok(scene_json(&scene)),
        None => not_found(format!("unknown scene id: {}", id)),
    }
}

async fn start_scene(Path(id): Path<String>) -> impl IntoResponse {
    let Some(scene) = spaph_app::scene_by_id(&id) else {
        return not_found(format!("unknown scene id: {}", id));
    };
    if let Some(error) = scene.error.clone() {
        return bad_request(error);
    }
    match on_console(move || {
        spaph_app::scene_start(&scene.path, |plugin_id| {
            crate::console().close_editor(plugin_id);
        })?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

async fn end_scene() -> impl IntoResponse {
    match on_console(|| {
        spaph_app::scene_end(|plugin_id| {
            crate::console().close_editor(plugin_id);
        });
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

/// Gig-view tap on a setlist entry: load its session (if any) on the console
/// thread, then render its sheet (if any). A failed session load is reported
/// in the body but never blocks the sheet, mirroring live-session's tap.
async fn open_scene_entry(Path((scene_id, idx)): Path<(String, usize)>) -> impl IntoResponse {
    let Some(scene) = spaph_app::scene_by_id(&scene_id) else {
        return not_found(format!("unknown scene id: {scene_id}"));
    };
    let Some(entry) = scene.entries.get(idx) else {
        return not_found(format!("scene {scene_id} has no entry {idx}"));
    };
    let mut session_error: Option<String> = None;
    if let Some(session) = &entry.session {
        if session.exists {
            match spaph_app::session_by_id(&session.id) {
                Some(session_entry) => {
                    match on_console(move || {
                        crate::console().load_session(session_entry)?;
                        Ok(())
                    })
                    .await
                    {
                        Ok(()) => events::status_changed(status_json()),
                        Err(e) => session_error = Some(e.to_string()),
                    }
                }
                None => session_error = Some("session not found in catalog".to_string()),
            }
        } else {
            session_error = Some("session file not found".to_string());
        }
    }
    let (mut sheet, mut sheet_error) = (None::<Value>, None::<String>);
    if let Some(sheet_ref) = &entry.sheet {
        if sheet_ref.exists {
            match super::gig::render_sheet(&sheet_ref.path) {
                Ok(rendered) => {
                    sheet = Some(json!({
                        "html": rendered.html,
                        "warnings": rendered.warnings,
                    }));
                }
                Err(e) => sheet_error = Some(e),
            }
        } else {
            sheet_error = Some("sheet file not found".to_string());
        }
    }
    ok(json!({
        "status": status_json(),
        "entry": entry_json(entry),
        "session_error": session_error,
        "sheet": sheet,
        "sheet_error": sheet_error,
    }))
}

async fn get_status() -> impl IntoResponse {
    ok(status_json())
}

// ---- backing tracks (playalong) -------------------------------------------

#[derive(Deserialize)]
struct BackingLoadReq {
    file: String,
}

#[derive(Deserialize)]
struct BackingSeekReq {
    position_secs: Option<f64>,
    delta_secs: Option<f64>,
}

#[derive(Deserialize)]
struct BackingGainReq {
    db: f32,
}

async fn run_backing_op<F>(f: F) -> Result<Value, spaph_app::AppError>
where
    F: FnOnce() -> spaph_app::AppResult<spaph_app::BackingStatusView> + Send + 'static,
{
    let view = on_console(f).await?;
    let data = backing_view_json(&view);
    events::backing_changed(data.clone());
    Ok(data)
}

fn backing_result(r: Result<Value, spaph_app::AppError>) -> impl IntoResponse {
    match r {
        Ok(data) => ok_status(data),
        Err(e) => app_error(e),
    }
}

async fn get_backing() -> impl IntoResponse {
    ok(backing_json())
}

async fn list_backing_tracks() -> impl IntoResponse {
    let tracks = on_console(|| Ok::<_, spaph_app::AppError>(spaph_app::backing_tracks()))
        .await
        .unwrap_or_default();
    ok(json!(
        tracks
            .iter()
            .map(|t| json!({ "file": t.file, "duration_secs": t.duration_secs }))
            .collect::<Vec<_>>()
    ))
}

async fn post_backing_load(Json(req): Json<BackingLoadReq>) -> impl IntoResponse {
    backing_result(run_backing_op(move || spaph_app::backing_load(&req.file)).await).into_response()
}

async fn post_backing_play() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_play).await).into_response()
}

async fn post_backing_pause() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_pause).await).into_response()
}

async fn post_backing_stop() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_stop).await).into_response()
}

async fn post_backing_begin() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_begin).await).into_response()
}

async fn post_backing_unload() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_unload).await).into_response()
}

async fn post_backing_seek(Json(req): Json<BackingSeekReq>) -> impl IntoResponse {
    let result = if let Some(pos) = req.position_secs {
        run_backing_op(move || spaph_app::backing_seek_to(pos)).await
    } else if let Some(delta) = req.delta_secs {
        run_backing_op(move || spaph_app::backing_seek_relative(delta)).await
    } else {
        Err(spaph_app::AppError::invalid(
            "seek needs position_secs or delta_secs",
        ))
    };
    backing_result(result).into_response()
}

async fn post_backing_gain(Json(req): Json<BackingGainReq>) -> impl IntoResponse {
    backing_result(run_backing_op(move || spaph_app::backing_set_gain(req.db)).await)
        .into_response()
}

async fn list_sessions() -> impl IntoResponse {
    ok(json!(
        spaph_app::session_catalog()
            .iter()
            .map(session_entry_json)
            .collect::<Vec<_>>()
    ))
}

async fn load_session(Path(id): Path<String>) -> impl IntoResponse {
    let Some(entry) = spaph_app::session_by_id(&id) else {
        return not_found(format!("unknown session id: {}", id));
    };
    match on_console(move || {
        crate::console().load_session(entry)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

async fn apply_rig(Path(id): Path<String>) -> impl IntoResponse {
    let Some(rig) = spaph_app::script_catalog()
        .into_iter()
        .find(|s| s.id == id && s.kind.as_str() == "rig")
    else {
        return not_found(format!("unknown rig id: {}", id));
    };
    match on_console(move || {
        crate::console().apply_rig(rig)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

async fn delete_rig(Path(id): Path<String>) -> impl IntoResponse {
    match spaph_app::delete_rig(&id) {
        Ok(_) => ok(json!({ "deleted": true, "id": id })),
        Err(e) => app_error(e),
    }
}

async fn list_rigs() -> impl IntoResponse {
    ok(json!(
        spaph_app::rig_catalog()
            .iter()
            .map(script_json)
            .collect::<Vec<_>>()
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveRigReq {
    name: String,
}

async fn save_rig(Json(req): Json<SaveRigReq>) -> impl IntoResponse {
    match spaph_app::save_rig(&req.name) {
        Ok(path) => {
            let saved = spaph_app::rig_catalog()
                .into_iter()
                .find(|r| r.path == path);
            match saved {
                Some(rig) => ok(json!({ "rig": script_json(&rig) })),
                None => ok(json!({ "saved": true })),
            }
        }
        Err(e) => app_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveSessionReq {
    name: String,
    #[serde(default)]
    overwrite: bool,
}

async fn save_session(Json(req): Json<SaveSessionReq>) -> impl IntoResponse {
    if let Err(e) = spaph_app::validate_session_name(std::path::Path::new(&req.name)) {
        return bad_request(e.to_string());
    }
    let path = std::path::PathBuf::from(&req.name);
    let overwrite = req.overwrite;
    match on_console(move || spaph_app::save_session(&path, overwrite)).await {
        Ok(report) => ok(json!({
            "saved": report.saved.to_string_lossy(),
            "zip": report.zip,
            "warnings": report.warnings,
        })),
        Err(e) => app_error(e),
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
        .route("/status", get(get_status))
        .route("/events", get(ws_events))
        .layer(from_fn(require_auth))
}
