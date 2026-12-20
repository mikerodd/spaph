//! Plugin index, favorites, and persisted defaults shared by the CLI and web API.

use crate::{config, config_path, plugin_index_path, state_dir};
use spaph_types::Result;
use std::path::PathBuf;

pub fn web_plugin_id(path: &str, class_id: Option<&str>) -> String {
    // Stable, deterministic, web-only opaque id. Not security.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in path
        .as_bytes()
        .iter()
        .chain(std::iter::once(&0u8))
        .chain(class_id.unwrap_or("").as_bytes())
    {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

pub fn ensure_web_ids(entries: &mut [serde_json::Value]) {
    for e in entries {
        let Some(obj) = e.as_object_mut() else {
            continue;
        };
        let has = obj.get("web_id").and_then(|v| v.as_str()).is_some();
        if has {
            continue;
        }
        let path = obj.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let class_id = obj.get("class_id").and_then(|v| v.as_str());
        obj.insert(
            "web_id".into(),
            serde_json::Value::String(web_plugin_id(path, class_id)),
        );
    }
}

pub fn read_plugin_index() -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(plugin_index_path()).unwrap_or_default();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let mut entries = v
        .get_mut("entries")
        .and_then(|e| e.as_array_mut())
        .map(|a| std::mem::take(a))
        .unwrap_or_default();
    ensure_web_ids(&mut entries);
    entries
}

pub fn find_index_entry_by_web_id(web_id: &str) -> Option<serde_json::Value> {
    read_plugin_index()
        .into_iter()
        .find(|e| e.get("web_id").and_then(|v| v.as_str()) == Some(web_id))
}

pub fn fav_file_path() -> PathBuf {
    state_dir().join("plugin-favorites.json")
}

pub fn load_favorites() -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(fav_file_path()).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    v.get("favorites")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
}

pub fn save_favorites(favs: &[serde_json::Value]) -> Result<()> {
    let index = serde_json::json!({"version": 1, "favorites": favs});
    std::fs::create_dir_all(state_dir()).map_err(|e| {
        spaph_types::SpaphError::Plugin(format!(
            "cannot create state directory {}: {}",
            state_dir().display(),
            e
        ))
    })?;
    std::fs::write(
        fav_file_path(),
        serde_json::to_string_pretty(&index).unwrap(),
    )
    .map_err(|e| spaph_types::SpaphError::Plugin(e.to_string()))?;
    Ok(())
}

pub fn save_config_defaults() -> std::result::Result<(), String> {
    let Some(path) = config_path() else {
        return Err("no config file path".into());
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    let cfg = config().read().map_err(|e| e.to_string())?.clone();
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

