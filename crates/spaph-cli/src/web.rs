use axum::{
    Json, Router,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{net::SocketAddr, sync::OnceLock};
use tokio::sync::broadcast;

use crate::web_auth::{self, PairError};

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

/// Run a fallible operation on the console thread from a Tokio worker.
async fn on_console<T, F>(f: F) -> std::result::Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> std::result::Result<T, String> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || crate::console::run_on_console_thread(f)).await {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(Ok(Err(e))) | Ok(Err(e)) => Err(e),
        Err(e) => Err(format!("console task failed: {}", e)),
    }
}

fn plugin_json(p: &spaph_app::PluginView) -> Value {
    let midi = p
        .midi_connections
        .iter()
        .map(|c| {
            json!({
                "bus": c.port,
                "device": c.device,
                "channel": c.channel,
                "note_min": c.note_range.map(|r| r.0),
                "note_max": c.note_range.map(|r| r.1),
                "transpose": c.transpose,
                "event_filter": c.event_filter,
            })
        })
        .collect::<Vec<_>>();
    json!({
        "id": p.id,
        "plugin_id": p.plugin_id,
        "name": p.name,
        "alias": p.alias,
        "format": p.format,
        "gain": p.gain,
        "audio_armed": p.audio_armed,
        "audio_output": p.audio_output,
        "midi_connections": midi,
    })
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
    // Load on the console thread, exactly like `plugin load`, so the instance and its later
    // editor window share the thread they expect.
    let result = on_console(move || {
        let info = spaph_app::load_plugin(
            std::path::Path::new(&path),
            class_id.as_deref(),
            alias.as_deref(),
        )
        .map_err(|e| e.to_string())?;
        // Web loads auto-connect defaults, like `plugin load ... auto`.
        let _ = spaph_app::connect_defaults(info.id);
        crate::plugin::apply_editor_action(info.editor);
        crate::console::pump_editors();
        let view = spaph_app::plugin_view(info.id)
            .ok_or_else(|| "loaded plugin was not registered".to_string())?;
        let mut obj = plugin_json(&view);
        // ensure exact plugin_id from request
        if let Value::Object(ref mut m) = obj {
            m.insert("plugin_id".into(), Value::String(requested_id));
        }
        Ok(obj)
    })
    .await;
    match result {
        Ok(obj) => {
            emit_event("plugin.loaded", obj.clone());
            emit_event("status.changed", status_json());
            ok(json!({"plugin": obj}))
        }
        Err(e) => bad_request(e),
    }
}

async fn unload_plugin(Path(id): Path<u32>) -> impl IntoResponse {
    // Use the same teardown path as `plugin unload`: stop its MIDI connection,
    // detach it from the audio graph, drop its links, and then remove it. This also
    // closes its editor on the console thread that owns the window.
    match on_console(move || {
        crate::console::close_editor_window(id);
        spaph_app::unload_plugin(id).map_err(|e| e.to_string())
    })
    .await
    {
        Ok(()) => {
            emit_event("plugin.unloaded", json!({"id": id}));
            emit_event("status.changed", status_json());
            ok(json!({"id": id, "unloaded": true}))
        }
        Err(e) => not_found(e),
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
    if favs.len() != before {
        if let Err(e) = spaph_app::save_favorites(&favs) {
            return internal(e);
        }
    }
    ok(json!({"plugin_id": plugin_id, "removed": favs.len() != before}))
}

async fn midi_inputs() -> impl IntoResponse {
    match spaph_midi::list_input_ports() {
        Ok(ports) => ok(json!(ports)),
        Err(e) => internal(e),
    }
}

async fn audio_outputs() -> impl IntoResponse {
    match spaph_audio::list_devices() {
        Ok(devices) => ok(json!(devices)),
        Err(e) => internal(e),
    }
}

async fn get_defaults() -> impl IntoResponse {
    let d = spaph_app::defaults();
    ok(json!({"midi_input": d.midi_input, "audio_output": d.audio_output}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultsReq {
    midi_input: Option<String>,
    audio_output: Option<String>,
}

async fn put_defaults(Json(req): Json<DefaultsReq>) -> impl IntoResponse {
    // Apply an audio-output change at runtime: resolve the device name to an index and switch
    // the stream (set_output_device restarts it). The live index is owned by spaph_audio, so
    // future `audio connect <id>` calls use the new default.
    let old_audio = spaph_app::defaults().audio_output;
    if req.audio_output != old_audio {
        let idx = match &req.audio_output {
            None => None,
            Some(name) => match crate::audio::resolve_device_arg(name) {
                Ok(i) => Some(i),
                Err(e) => return bad_request(e),
            },
        };
        if let Err(e) = spaph_audio::set_output_device(idx) {
            return bad_request(e);
        }
    }
    // Only midi_input and audio_output may be changed via API.
    let data = match spaph_app::set_defaults(req.midi_input, req.audio_output) {
        Ok(d) => json!({"midi_input": d.midi_input, "audio_output": d.audio_output}),
        Err(spaph_types::SpaphError::Config(e)) => return internal(e),
        Err(e) => return internal(e),
    };
    emit_event("defaults.changed", data.clone());
    emit_event("status.changed", status_json());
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

fn scene_json(scene: &spaph_app::SceneInfo) -> Value {
    json!({
        "id": scene.id,
        "name": scene.name,
        "description": scene.description,
        "sessions": scene.sessions.iter().map(|s| json!({
            "id": s.id,
            "name": s.name,
            "exists": s.exists,
        })).collect::<Vec<_>>(),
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
    ok(json!(filtered.iter().map(|s| script_json(s)).collect::<Vec<_>>()))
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
            let _ = crate::console::close_editor_window(plugin_id);
        })
        .map_err(|e| e.to_string())?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => bad_request(e),
    }
}

async fn end_scene() -> impl IntoResponse {
    match on_console(|| {
        spaph_app::scene_end(|plugin_id| {
            let _ = crate::console::close_editor_window(plugin_id);
        });
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => bad_request(e),
    }
}

async fn get_status() -> impl IntoResponse {
    ok(status_json())
}

async fn list_sessions() -> impl IntoResponse {
    ok(json!(spaph_app::session_catalog()
        .iter()
        .map(session_entry_json)
        .collect::<Vec<_>>()))
}

async fn load_session(Path(id): Path<String>) -> impl IntoResponse {
    let Some(entry) = spaph_app::session_by_id(&id) else {
        return not_found(format!("unknown session id: {}", id));
    };
    if !entry.loadable {
        return conflict(
            entry
                .reason
                .clone()
                .unwrap_or_else(|| "session is not loadable".to_string()),
        );
    }
    match on_console(move || {
        crate::session::load_session_entry(&entry)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => bad_request(e),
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
        crate::rig::apply_rig(&rig)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => bad_request(e),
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

fn header_str<'a>(headers: &'a HeaderMap, name: header::HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The `Host` of an `Origin` header, or the whole value when it has no scheme.
fn origin_host(origin: &str) -> &str {
    origin.split_once("://").map(|(_, rest)| rest).unwrap_or(origin)
}

/// Whether the request's `Origin` (if any) is the same host as `Host`.
fn origin_matches_host(headers: &HeaderMap) -> bool {
    match (header_str(headers, header::HOST), header_str(headers, header::ORIGIN)) {
        (_, None) => true,
        (Some(host), Some(origin)) => origin_host(origin).eq_ignore_ascii_case(host),
        (None, Some(_)) => false,
    }
}

fn unauthorized(message: &str) -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"ok": false, "error": {"code": "UNAUTHORIZED", "message": message}})),
    )
        .into_response()
}

/// Reject requests whose browser origin is not the host they reached.
async fn origin_guard(req: axum::extract::Request, next: Next) -> Response {
    if !origin_matches_host(req.headers()) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"ok": false, "error": {"code": "FORBIDDEN", "message": "origin not allowed"}})),
        )
            .into_response();
    }
    next.run(req).await
}

/// Require the session cookie (browser) or bearer token (scripts).
async fn require_auth(req: axum::extract::Request, next: Next) -> Response {
    let auth = web_auth::auth();
    let allowed = auth.valid_cookie(header_str(req.headers(), header::COOKIE))
        || auth.valid_bearer(header_str(req.headers(), header::AUTHORIZATION));
    if allowed {
        next.run(req).await
    } else {
        unauthorized("pairing required")
    }
}

#[derive(Deserialize)]
struct PairReq {
    code: String,
}

/// Exchange the console pairing code for the session cookie.
async fn pair(Json(req): Json<PairReq>) -> Response {
    match web_auth::auth().check_pair_code(&req.code) {
        Ok(()) => {
            let mut res = ok(json!({"paired": true})).into_response();
            if let Ok(value) = HeaderValue::from_str(&web_auth::auth().cookie_header()) {
                res.headers_mut().insert(header::SET_COOKIE, value);
            }
            res
        }
        Err(PairError::WrongCode) => unauthorized("invalid pairing code"),
        Err(PairError::TooManyAttempts) => (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"ok": false, "error": {"code": "TOO_MANY_ATTEMPTS", "message": "too many pairing attempts; wait a minute"}})),
        )
            .into_response(),
    }
}

fn cors_layer(app: Router) -> Router {
    use axum::middleware::from_fn;
    async fn cors(req: axum::extract::Request, next: Next) -> Response {
        let origin = header_str(req.headers(), header::ORIGIN).map(str::to_string);
        let allowed = origin.is_some() && origin_matches_host(req.headers());
        if req.method() == Method::OPTIONS {
            let mut res = StatusCode::NO_CONTENT.into_response();
            if allowed {
                let h = res.headers_mut();
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_ORIGIN,
                    HeaderValue::from_str(origin.as_deref().unwrap_or("")).unwrap(),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_METHODS,
                    HeaderValue::from_static("GET,POST,PUT,DELETE,OPTIONS"),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    HeaderValue::from_static("Content-Type, Authorization"),
                );
                h.insert(
                    header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
                    HeaderValue::from_static("true"),
                );
            }
            return res;
        }
        let mut res = next.run(req).await;
        if allowed {
            let h = res.headers_mut();
            h.insert(header::VARY, HeaderValue::from_static("Origin"));
            if let Ok(value) = HeaderValue::from_str(origin.as_deref().unwrap_or("")) {
                h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
            }
        }
        res
    }
    app.layer(from_fn(cors))
}

fn resolve_relative(base: Option<&std::path::Path>, path: &std::path::Path) -> std::path::PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match base {
        Some(base) => base.join(path),
        None => path.to_path_buf(),
    }
}

fn web_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("SPAPH_WEB_DIR") {
        return std::path::PathBuf::from(dir);
    }

    let config_dir = spaph_app::config_dir();
    if let Ok(cfg) = spaph_app::config().read() {
        if let Some(dir) = &cfg.web_dir {
            return resolve_relative(config_dir.as_deref(), dir);
        }
    }

    let exe_web = spaph_app::exe_dir().join("web");
    if exe_web.is_dir() {
        return exe_web;
    }

    // Development fallback when running from the source tree (`cargo run`).
    let manifest_web = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web");
    if manifest_web.is_dir() {
        return manifest_web;
    }

    exe_web
}

pub async fn serve(port: u16) -> std::io::Result<()> {
    let state = WebState {
        events: events().clone(),
    };
    let web = web_dir();
    if !web.is_dir() {
        eprintln!("warning: web client directory not found: {}", web.display());
    }
    let protected = Router::new()
        .route("/plugins/available", get(list_available))
        .route("/plugins/loaded", get(list_loaded))
        .route("/plugins/load", post(load_plugin))
        .route("/plugins/{id}", delete(unload_plugin))
        .route("/favorites", get(get_favorites).post(add_favorite))
        .route("/favorites/{plugin_id}", delete(remove_favorite))
        .route("/midi/inputs", get(midi_inputs))
        .route("/audio/outputs", get(audio_outputs))
        .route("/defaults", get(get_defaults).put(put_defaults))
        .route("/kinds", get(list_kinds))
        .route("/scripts", get(list_scripts))
        .route("/scenes", get(list_scenes))
        .route("/scenes/end", post(end_scene))
        .route("/scenes/{id}", get(get_scene))
        .route("/scenes/{id}/start", post(start_scene))
        .route("/sessions", get(list_sessions))
        .route("/sessions/{id}/load", post(load_session))
        .route("/rigs/{id}/apply", post(apply_rig))
        .route("/status", get(get_status))
        .route("/events", get(ws_events))
        .layer(axum::middleware::from_fn(require_auth));
    let api = Router::new()
        .route("/pair", post(pair))
        .merge(protected)
        .layer(axum::middleware::from_fn(origin_guard));
    let app = Router::new()
        .nest("/api/v1", api)
        .with_state(state)
        .fallback_service(
            tower_http::services::ServeDir::new(web).append_index_html_on_directories(true),
        );
    let app = cors_layer(app);

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await
}

pub fn spawn(port: u16) {
    web_auth::announce(port);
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
