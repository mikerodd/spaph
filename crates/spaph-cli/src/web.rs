use axum::{
    Json, Router,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderValue, Method, StatusCode},
    response::IntoResponse,
    routing::{delete, get, post},
};
use serde::Deserialize;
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

fn ok(data: Value) -> (StatusCode, Json<Value>) {
    (StatusCode::OK, Json(json!({"ok": true, "data": data})))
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

/// Run a fallible operation on the console thread from a Tokio worker.
async fn on_console<T, F>(f: F) -> std::result::Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> std::result::Result<T, String> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || crate::run_on_console_thread(f)).await {
        Ok(Ok(Ok(value))) => Ok(value),
        Ok(Ok(Err(e))) | Ok(Err(e)) => Err(e),
        Err(e) => Err(format!("console task failed: {}", e)),
    }
}

fn loaded_plugin_json(
    p: &spaph_core::PluginSummary,
    mgr: &spaph_core::PluginManager,
    audio_armed_ids: &[u32],
) -> Value {
    let midi = mgr
        .midi_connections(p.id)
        .into_iter()
        .map(|c| {
            let range = c
                .note_range
                .map(|(lo, hi)| format!("{}-{}", crate::note_name(lo), crate::note_name(hi)));
            json!({
                "port": c.port,
                "channel": c.channel,
                "note_range": range,
                "event_filter": format!("{:?}", c.event_filter),
            })
        })
        .collect::<Vec<_>>();
    let audio_armed = audio_armed_ids.contains(&p.id);
    let audio_output = if audio_armed {
        Some(
            spaph_audio::device_name(spaph_audio::get_device_index())
                .unwrap_or_else(|| "default".to_string()),
        )
    } else {
        None
    };
    let path_str = p.path.to_string_lossy();
    let plugin_id = crate::web_plugin_id(&path_str, None::<&str>); // best-effort; VST3 class unknown in summary
    // Try to match by path+class_id from index
    let plugin_id = crate::read_plugin_index()
        .into_iter()
        .find(|e| e.get("path").and_then(|v| v.as_str()) == Some(path_str.as_ref()))
        .and_then(|e| {
            e.get("web_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or(plugin_id);
    json!({
        "id": p.id,
        "plugin_id": plugin_id,
        "name": p.name,
        "alias": p.alias,
        "format": format!("{:?}", p.format),
        "audio_armed": audio_armed,
        "audio_output": audio_output,
        "midi_connections": midi,
    })
}

async fn list_loaded() -> impl IntoResponse {
    let mgr = crate::manager().lock().unwrap();
    let list = mgr.list();
    let audio_armed = spaph_audio::active_ids();
    let out: Vec<Value> = list
        .iter()
        .map(|p| loaded_plugin_json(p, &mgr, &audio_armed))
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
    let entries = crate::read_plugin_index();
    let favs = crate::load_favorites();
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
    let Some(entry) = crate::find_index_entry_by_web_id(&req.plugin_id) else {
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
        let id = crate::load_plugin(
            &std::path::PathBuf::from(&path),
            class_id.as_deref(),
            alias.as_deref(),
            true, // web always auto-connects defaults
        )
        .map_err(|e| e.to_string())?;
        let mgr = crate::manager().lock().unwrap();
        let audio_armed = spaph_audio::active_ids();
        let p = mgr
            .list()
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| "loaded plugin was not registered".to_string())?;
        let mut obj = loaded_plugin_json(&p, &mgr, &audio_armed);
        // ensure exact plugin_id from request
        if let Value::Object(ref mut m) = obj {
            m.insert("plugin_id".into(), Value::String(requested_id));
        }
        // `open_editor_window` takes the manager lock again, so release it first: the mutex is
        // not reentrant and this whole closure runs on the console thread.
        drop(mgr);
        // Show the plugin editor by default, like `plugin show`. A plugin without an editor (or
        // a host that cannot open a window) must not fail the load itself.
        if let Err(e) = crate::open_editor_window(id) {
            tracing::warn!("could not open editor for plugin {}: {}", id, e);
        }
        Ok(obj)
    })
    .await;
    match result {
        Ok(obj) => {
            emit_event("plugin.loaded", obj.clone());
            ok(json!({"plugin": obj}))
        }
        Err(e) => bad_request(e),
    }
}

async fn unload_plugin(Path(id): Path<u32>) -> impl IntoResponse {
    // Use the same teardown path as `plugin unload`: stop its MIDI connection,
    // detach it from the audio graph, drop its links, and then remove it. This also
    // closes its editor on the console thread that owns the window.
    match on_console(move || crate::unload_plugin(id)).await {
        Ok(()) => {
            emit_event("plugin.unloaded", json!({"id": id}));
            ok(json!({"id": id, "unloaded": true}))
        }
        Err(e) => not_found(e),
    }
}

async fn get_favorites() -> impl IntoResponse {
    let favs = crate::load_favorites();
    let index = crate::read_plugin_index();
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
                .unwrap_or_else(|| crate::web_plugin_id(path, class_id));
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
    let Some(entry) = crate::find_index_entry_by_web_id(&req.plugin_id) else {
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
    let mut favs = crate::load_favorites();
    let exists = favs.iter().any(|f| {
        f.get("plugin_id").and_then(|v| v.as_str()) == Some(&req.plugin_id)
            || (f.get("path").and_then(|v| v.as_str()) == Some(&path)
                && f.get("class_id").and_then(|v| v.as_str()) == class_id.as_deref())
    });
    if !exists {
        favs.push(
            json!({"plugin_id": req.plugin_id, "path": path, "class_id": class_id, "name": name}),
        );
        if let Err(e) = crate::save_favorites(&favs) {
            return internal(e);
        }
    }
    ok(json!({"favorite": {"plugin_id": req.plugin_id}}))
}

async fn remove_favorite(Path(plugin_id): Path<String>) -> impl IntoResponse {
    let mut favs = crate::load_favorites();
    let before = favs.len();
    favs.retain(|f| {
        let fid = f.get("plugin_id").and_then(|v| v.as_str());
        if let Some(fid) = fid {
            return fid != plugin_id;
        }
        // fallback old entry: compare by resolved id
        let path = f.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let class_id = f.get("class_id").and_then(|v| v.as_str());
        crate::web_plugin_id(path, class_id) != plugin_id
    });
    if favs.len() != before {
        if let Err(e) = crate::save_favorites(&favs) {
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
    let cfg = crate::config().read().unwrap();
    ok(json!({"midi_input": cfg.defaults.midi_input, "audio_output": cfg.defaults.audio_output}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultsReq {
    midi_input: Option<String>,
    audio_output: Option<String>,
}

async fn put_defaults(Json(req): Json<DefaultsReq>) -> impl IntoResponse {
    // Apply an audio-output change at runtime: resolve the device name to an index and switch
    // the stream (set_output_device restarts it). Keep audio_defaults in sync so future
    // `audio connect <id>` calls use the new default.
    let old_audio = crate::config()
        .read()
        .unwrap()
        .defaults
        .audio_output
        .clone();
    if req.audio_output != old_audio {
        let idx = match &req.audio_output {
            None => None,
            Some(name) => match crate::resolve_device_arg(name) {
                Ok(i) => Some(i),
                Err(e) => return bad_request(e),
            },
        };
        if let Err(e) = spaph_audio::set_output_device(idx) {
            return bad_request(e);
        }
        let mut d = crate::audio_defaults().lock().unwrap();
        d.device_index = idx;
    }
    // Only midi_input and audio_output may be changed via API.
    {
        let mut cfg = crate::config().write().unwrap();
        cfg.defaults.midi_input = req.midi_input;
        cfg.defaults.audio_output = req.audio_output;
    }
    if let Err(e) = crate::save_config_defaults() {
        return internal(e);
    }
    let cfg = crate::config().read().unwrap();
    let data =
        json!({"midi_input": cfg.defaults.midi_input, "audio_output": cfg.defaults.audio_output});
    emit_event("defaults.changed", data.clone());
    ok(data)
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

fn cors_layer(app: Router) -> Router {
    use axum::http::Request;
    use axum::middleware::Next;
    async fn cors(req: Request<axum::body::Body>, next: Next) -> impl IntoResponse {
        if req.method() == Method::OPTIONS {
            let mut res = StatusCode::NO_CONTENT.into_response();
            let h = res.headers_mut();
            h.insert("Access-Control-Allow-Origin", HeaderValue::from_static("*"));
            h.insert(
                "Access-Control-Allow-Methods",
                HeaderValue::from_static("GET,POST,PUT,DELETE,OPTIONS"),
            );
            h.insert(
                "Access-Control-Allow-Headers",
                HeaderValue::from_static("Content-Type"),
            );
            return res;
        }
        let mut res = next.run(req).await;
        res.headers_mut()
            .insert("Access-Control-Allow-Origin", HeaderValue::from_static("*"));
        res
    }
    app.layer(axum::middleware::from_fn(cors))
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

    let config_dir = crate::config_dir();
    if let Ok(cfg) = crate::config().read() {
        if let Some(dir) = &cfg.web_dir {
            return resolve_relative(config_dir.as_deref(), dir);
        }
    }

    let exe_web = crate::exe_dir().join("web");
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
    let app = Router::new()
        .route("/api/plugins/available", get(list_available))
        .route("/api/plugins/loaded", get(list_loaded))
        .route("/api/plugins/load", post(load_plugin))
        .route("/api/plugins/{id}", delete(unload_plugin))
        .route("/api/favorites", get(get_favorites).post(add_favorite))
        .route("/api/favorites/{plugin_id}", delete(remove_favorite))
        .route("/api/midi/inputs", get(midi_inputs))
        .route("/api/audio/outputs", get(audio_outputs))
        .route("/api/defaults", get(get_defaults).put(put_defaults))
        .route("/api/events", get(ws_events))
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
