use super::views::*;
use super::*;

pub(super) async fn list_preset_files(Path(id): Path<u32>) -> Response {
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
pub(super) struct CapturePresetReq {
    name: String,
}

pub(super) async fn capture_preset(
    Path(id): Path<u32>,
    Json(req): Json<CapturePresetReq>,
) -> Response {
    let name = req.name;
    match on_console_typed(move || spaph_app::capture_plugin_preset(id, &name)).await {
        Ok(entry) => ok(json!({ "preset": preset_json(&entry) })).into_response(),
        Err(e) => app_error(e).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LoadPresetReq {
    preset_id: String,
}

pub(super) async fn load_preset_file(
    Path(id): Path<u32>,
    Json(req): Json<LoadPresetReq>,
) -> Response {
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
