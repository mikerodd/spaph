use super::views::*;
use super::*;

pub(super) async fn list_loaded() -> impl IntoResponse {
    let out: Vec<Value> = spaph_app::armed_plugin_views()
        .iter()
        .map(plugin_json)
        .collect();
    ok(json!(out))
}

#[derive(Deserialize, Default)]
pub(super) struct AvailableQuery {
    q: Option<String>,
    favorite: Option<String>,
}

pub(super) fn is_fav(favs: &[Value], web_id: &str, path: &str, class_id: Option<&str>) -> bool {
    favs.iter().any(|f| {
        if let Some(fid) = f.get("plugin_id").and_then(|v| v.as_str()) {
            return fid == web_id;
        }
        f.get("path").and_then(|v| v.as_str()) == Some(path)
            && f.get("class_id").and_then(|v| v.as_str()) == class_id
    })
}

pub(super) async fn list_available(Query(q): Query<AvailableQuery>) -> impl IntoResponse {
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

/// Rescan `plugin_dirs` and rebuild the plugin index (the web counterpart
/// of CLI `plugin scan`). Runs on the console thread like the CLI command;
/// the scan only walks directories and reads moduleinfo, so it stays short.
pub(super) async fn scan_plugins() -> impl IntoResponse {
    match on_console(spaph_app::scan_plugins).await {
        Ok(report) => ok(json!({
            "count": report.count,
            "warning": report.warning,
        })),
        Err(e) => app_error(e),
    }
}

#[derive(Deserialize)]
pub(super) struct LoadReq {
    plugin_id: String,
    alias: Option<String>,
    #[serde(default)]
    auto_connect: bool,
}

pub(super) async fn load_plugin(Json(req): Json<LoadReq>) -> impl IntoResponse {
    let Some(entry) = spaph_app::find_index_entry_by_web_id(&req.plugin_id) else {
        return not_found(format!("unknown plugin_id: {}", req.plugin_id));
    };
    let (path, class_id, _) = index_entry_fields(&entry);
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

pub(super) async fn unload_plugin(Path(id): Path<u32>) -> impl IntoResponse {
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
pub(super) struct GainReq {
    gain: f32,
}

pub(super) async fn put_plugin_gain(
    Path(id): Path<u32>,
    Json(req): Json<GainReq>,
) -> impl IntoResponse {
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
pub(super) struct EditorReq {
    open: bool,
}

/// Show or hide a plugin's editor window (Engines view). Opening creates
/// the editor lazily, exactly like `plugin show` on the console.
pub(super) async fn post_plugin_editor(
    Path(id): Path<u32>,
    Json(req): Json<EditorReq>,
) -> impl IntoResponse {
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
