//! Plugin index, favorites, preset scanning, and default config persistence.

use crate::*;
use spaph_app::{load_favorites, save_favorites, web_plugin_id};

pub(crate) use spaph_app::plugin_index_path;

pub(crate) fn scan_plugins() -> Result<OutputBuffer> {
    let mut out = OutputBuffer::default();
    let cfg = config().read().map(|c| c.clone()).unwrap_or_default();
    if cfg.plugin_dirs.is_empty() {
        out.warning("warning: no plugin_dirs configured in spaph.json; nothing to scan");
        return Ok(out);
    }
    let mut entries = Vec::new();
    for root in &cfg.plugin_dirs {
        let root = spaph_config::expand_home(root);
        if !root.exists() {
            continue;
        }
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            let rd = match std::fs::read_dir(&dir) {
                Ok(r) => r,
                Err(_) => continue,
            };
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    if p.extension().map(|e| e == "vst3").unwrap_or(false) {
                        let bundle = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let classes = spaph_vst3::list_classes(&p).unwrap_or_default();
                        if classes.is_empty() {
                            let path = p.display().to_string();
                            entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": bundle, "format": "VST3", "path": path, "bundle_name": bundle}));
                        } else {
                            for (name, cid) in classes {
                                let path = p.display().to_string();
                                entries.push(serde_json::json!({"web_id": web_plugin_id(&path, Some(&cid)), "name": name, "format": "VST3", "path": path, "class_id": cid, "bundle_name": bundle}));
                            }
                        }
                        continue;
                    }
                    if p.extension().map(|e| e == "lv2").unwrap_or(false) {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let path = p.display().to_string();
                        entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": name, "format": "LV2", "path": path}));
                        continue;
                    }
                    stack.push(p);
                } else {
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    if ext == "so" || ext == "dll" || ext == "vst" {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let path = p.display().to_string();
                        entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": name, "format": "VST2", "path": path}));
                    }
                }
            }
        }
    }
    let index = serde_json::json!({"version": 1, "entries": entries});
    std::fs::create_dir_all(state_dir()).map_err(|e| {
        spaph_types::SpaphError::Plugin(format!(
            "cannot create state directory {}: {}",
            state_dir().display(),
            e
        ))
    })?;
    std::fs::write(
        plugin_index_path(),
        serde_json::to_string_pretty(&index).unwrap(),
    )
    .map_err(|e| spaph_types::SpaphError::Plugin(e.to_string()))?;
    out.line(format!(
        "Scanned {} plugins -> {}",
        entries.len(),
        plugin_index_path().display()
    ));
    Ok(out)
}

pub(crate) fn list_available(pattern: Option<&str>) -> Result<Vec<String>> {
    let path = plugin_index_path();
    let text = std::fs::read_to_string(&path).map_err(|e| {
        spaph_types::SpaphError::Plugin(format!("no index (run 'plugin scan'): {}", e))
    })?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| spaph_types::SpaphError::Plugin(e.to_string()))?;
    let mut out = Vec::new();
    if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
        let filtered: Vec<&serde_json::Value> = entries
            .iter()
            .filter(|e| match pattern {
                None => true,
                Some(p) => {
                    let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    let bundle = e.get("bundle_name").and_then(|x| x.as_str()).unwrap_or("");
                    let lower = p.to_lowercase();
                    name.to_lowercase().contains(&lower) || bundle.to_lowercase().contains(&lower)
                }
            })
            .collect();
        out.push(format!("{} matching plugins:", filtered.len()));
        for e in filtered {
            let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("?");
            let fmt = e.get("format").and_then(|x| x.as_str()).unwrap_or("?");
            let path = e.get("path").and_then(|x| x.as_str()).unwrap_or("?");
            out.push(format!("  [{}] {}  {}", fmt, name, path));
        }
    }
    Ok(out)
}

pub(crate) fn resolve_plugin_ref(token: &str) -> Result<(String, Option<String>, String)> {
    // returns (path, class_id, name)
    let (path_str, class_id) = match token.split_once(',') {
        Some((p, c)) => (p.to_string(), Some(c.to_string())),
        None => (token.to_string(), None),
    };
    if std::path::Path::new(&path_str).exists() || path_str.contains('/') {
        let name = std::path::Path::new(&path_str)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&path_str)
            .to_string();
        return Ok((path_str, class_id, name));
    }
    // search index by name
    let text = std::fs::read_to_string(plugin_index_path()).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
        for e in entries {
            let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case(&path_str) {
                let path = e
                    .get("path")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let cid = e
                    .get("class_id")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
                    .or(class_id);
                return Ok((path, cid, name.to_string()));
            }
        }
    }
    Err(spaph_types::SpaphError::Plugin(format!(
        "plugin not found: {}",
        token
    )))
}

pub(crate) fn fav_add(token: &str) -> Result<Vec<String>> {
    let (path, class_id, name) = resolve_plugin_ref(token)?;
    let mut favs = load_favorites();
    // dedup
    let exists = favs.iter().any(|f| {
        f.get("path").and_then(|x| x.as_str()) == Some(&path)
            && f.get("class_id").and_then(|x| x.as_str()) == class_id.as_deref()
    });
    let mut out = Vec::new();
    if !exists {
        favs.push(serde_json::json!({"path": path, "class_id": class_id, "name": name}));
        save_favorites(&favs)?;
        out.push(format!("Added favorite: {}", name));
    } else {
        out.push(format!("Already a favorite: {}", name));
    }
    Ok(out)
}

pub(crate) fn fav_remove(token: &str) -> Result<Vec<String>> {
    let (path, class_id, _) =
        resolve_plugin_ref(token).unwrap_or((token.to_string(), None, token.to_string()));
    let mut favs = load_favorites();
    let before = favs.len();
    favs.retain(|f| {
        !(f.get("path").and_then(|x| x.as_str()) == Some(&path)
            && f.get("class_id").and_then(|x| x.as_str()) == class_id.as_deref())
    });
    save_favorites(&favs)?;
    Ok(vec![format!("Removed {} favorite(s)", before - favs.len())])
}

pub(crate) fn fav_list() -> Result<Vec<String>> {
    let favs = load_favorites();
    let mut out = Vec::new();
    if favs.is_empty() {
        out.push("(no favorites)".to_string());
    } else {
        out.push(format!("{} favorites:", favs.len()));
        for f in favs {
            let name = f.get("name").and_then(|x| x.as_str()).unwrap_or("?");
            let path = f.get("path").and_then(|x| x.as_str()).unwrap_or("?");
            let cid = f.get("class_id").and_then(|x| x.as_str()).unwrap_or("");
            if cid.is_empty() {
                out.push(format!("  {}  {}", name, path));
            } else {
                out.push(format!("  {}  {}  ({})", name, path, cid));
            }
        }
    }
    Ok(out)
}



pub(crate) fn scan_presets(dir: &PathBuf) -> Vec<String> {
    fn walk(dir: &PathBuf, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                    let ext = ext.to_lowercase();
                    if ext == "vstpreset" || ext == "fxp" || ext == "fxb" {
                        out.push(p);
                    }
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    if files.is_empty() {
        vec!["(no preset files found)".to_string()]
    } else {
        files.iter().map(|f| f.display().to_string()).collect()
    }
}

