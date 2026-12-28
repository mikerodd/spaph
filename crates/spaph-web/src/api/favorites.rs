use super::*;

pub(super) async fn get_favorites() -> impl IntoResponse {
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
pub(super) struct FavReq {
    plugin_id: String,
}

pub(super) async fn add_favorite(Json(req): Json<FavReq>) -> impl IntoResponse {
    let Some(entry) = spaph_app::find_index_entry_by_web_id(&req.plugin_id) else {
        return not_found(format!("unknown plugin_id: {}", req.plugin_id));
    };
    let (path, class_id, name) = index_entry_fields(&entry);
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

pub(super) async fn remove_favorite(Path(plugin_id): Path<String>) -> impl IntoResponse {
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
