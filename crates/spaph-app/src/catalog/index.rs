//! Plugin-index lookup and favorite commands.

use super::*;

pub fn list_available(pattern: Option<&str>) -> AppResult<Vec<String>> {
    let path = plugin_index_path();
    let text = std::fs::read_to_string(&path)
        .map_err(|e| AppError::invalid(format!("no index (run 'plugin scan'): {}", e)))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| AppError::internal(e.to_string()))?;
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

pub fn resolve_plugin_ref(token: &str) -> AppResult<(String, Option<String>, String)> {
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
    if let Some(e) = find_index_entry_by_name(&path_str) {
        let name = e
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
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
        return Ok((path, cid, name));
    }
    Err(AppError::not_found(format!("plugin not found: {}", token)))
}

pub fn fav_add(token: &str) -> AppResult<Vec<String>> {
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

pub fn fav_remove(token: &str) -> AppResult<Vec<String>> {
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

pub fn fav_list() -> AppResult<Vec<String>> {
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

pub fn scan_presets(dir: &PathBuf) -> Vec<String> {
    let mut files = Vec::new();
    walk_files(dir, &mut files, &|p| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_lowercase().as_str(), "vstpreset" | "fxp" | "fxb"))
    });
    files.sort();
    if files.is_empty() {
        vec!["(no preset files found)".to_string()]
    } else {
        files.iter().map(|f| f.display().to_string()).collect()
    }
}
