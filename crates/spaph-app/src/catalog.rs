//! Plugin index, favorites, and persisted defaults shared by the CLI and web API.

use crate::{AppError, AppResult, config, config_path, plugin_index_path, state_dir, working_dir};
use std::path::{Path, PathBuf};

/// Stable, deterministic opaque id for a string. Not a security mechanism.
pub fn opaque_id(seed: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

/// Resolve a configured scan directory (plugin/scene dirs). Relative
/// entries anchor to the startup working directory, never the process CWD
/// — a loaded plugin may have changed it (same rule as script/preset dirs).
pub(crate) fn resolve_scan_dir(dir: &Path) -> PathBuf {
    resolve_scan_dir_with(working_dir().map(|p| p.as_path()), dir)
}

fn resolve_scan_dir_with(base: Option<&Path>, dir: &Path) -> PathBuf {
    let dir = spaph_config::expand_home(dir);
    if dir.is_absolute() {
        dir
    } else {
        base.map(|b| b.join(&dir)).unwrap_or(dir)
    }
}

/// Opaque id of a plugin identity (`path` + class id).
pub fn web_plugin_id(path: &str, class_id: Option<&str>) -> String {
    opaque_id(&format!("{}\0{}", path, class_id.unwrap_or("")))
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
        .map(std::mem::take)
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

pub fn save_favorites(favs: &[serde_json::Value]) -> AppResult<()> {
    let index = serde_json::json!({"version": 1, "favorites": favs});
    std::fs::create_dir_all(state_dir()).map_err(|e| {
        AppError::internal(format!(
            "cannot create state directory {}: {}",
            state_dir().display(),
            e
        ))
    })?;
    std::fs::write(
        fav_file_path(),
        serde_json::to_string_pretty(&index).unwrap(),
    )
    .map_err(|e| AppError::internal(e.to_string()))?;
    Ok(())
}

pub fn save_config_defaults() -> AppResult<()> {
    let Some(path) = config_path() else {
        return Err(AppError::invalid("no config file path"));
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| AppError::internal(format!("cannot create {}: {}", dir.display(), e)))?;
    }
    let cfg = config()
        .read()
        .map_err(|e| AppError::internal(e.to_string()))?
        .clone();
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| AppError::internal(e.to_string()))?;
    std::fs::write(&path, text)
        .map_err(|e| AppError::internal(format!("cannot write {}: {}", path.display(), e)))
}

/// Result of rescanning the plugin directories.
pub struct ScanReport {
    pub lines: Vec<String>,
    pub warning: Option<String>,
}

/// Lowercased extension of a path (`""` when it has none).
fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
}

/// Index a VST3 module: a bundle directory or a legacy single-file module.
///
/// One entry per declared audio class, or a single entry named after the file
/// stem when the module declares none (flat modules carry no `moduleinfo.json`).
fn push_vst3_entries(path: &Path, entries: &mut Vec<serde_json::Value>) {
    let bundle = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let path_str = path.display().to_string();
    let classes = spaph_vst3::list_classes(path).unwrap_or_default();
    if classes.is_empty() {
        entries.push(serde_json::json!({"web_id": web_plugin_id(&path_str, None), "name": bundle, "format": "VST3", "path": path_str, "bundle_name": bundle}));
    } else {
        for (name, cid) in classes {
            entries.push(serde_json::json!({"web_id": web_plugin_id(&path_str, Some(&cid)), "name": name, "format": "VST3", "path": path_str, "class_id": cid, "bundle_name": bundle}));
        }
    }
}

/// Walk a plugin root and index every VST2/VST3/LV2 module found.
///
/// VST3 modules are indexed whether they are bundle directories or flat files:
/// the loader accepts both layouts (`spaph_vst3::Vst3Factory::can_load`), so the
/// catalog must too. A bundle is indexed as a whole and not descended into.
fn collect_plugin_entries(root: &Path) -> Vec<serde_json::Value> {
    let mut entries = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                match extension_lower(&p).as_str() {
                    "vst3" => push_vst3_entries(&p, &mut entries),
                    "lv2" => {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let path = p.display().to_string();
                        entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": name, "format": "LV2", "path": path}));
                    }
                    _ => stack.push(p),
                }
            } else {
                match extension_lower(&p).as_str() {
                    "vst3" => push_vst3_entries(&p, &mut entries),
                    "so" | "dll" | "vst" => {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let path = p.display().to_string();
                        entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": name, "format": "VST2", "path": path}));
                    }
                    _ => {}
                }
            }
        }
    }
    entries
}

pub fn scan_plugins() -> AppResult<ScanReport> {
    let mut lines: Vec<String> = Vec::new();
    let cfg = config().read().map(|c| c.clone()).unwrap_or_default();
    if cfg.plugin_dirs.is_empty() {
        return Ok(ScanReport {
            lines,
            warning: Some(
                "warning: no plugin_dirs configured in spaph.json; nothing to scan".to_string(),
            ),
        });
    }
    let mut entries = Vec::new();
    for root in &cfg.plugin_dirs {
        let root = resolve_scan_dir(root);
        if !root.exists() {
            continue;
        }
        entries.extend(collect_plugin_entries(&root));
    }
    let index = serde_json::json!({"version": 1, "entries": entries});
    std::fs::create_dir_all(state_dir()).map_err(|e| {
        AppError::internal(format!(
            "cannot create state directory {}: {}",
            state_dir().display(),
            e
        ))
    })?;
    std::fs::write(
        plugin_index_path(),
        serde_json::to_string_pretty(&index).unwrap(),
    )
    .map_err(|e| AppError::internal(e.to_string()))?;
    lines.push(format!(
        "Scanned {} plugins -> {}",
        entries.len(),
        plugin_index_path().display()
    ));
    Ok(ScanReport {
        lines,
        warning: None,
    })
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("spaph_catalog_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entry_names(entries: &[serde_json::Value]) -> Vec<String> {
        let mut names: Vec<String> = entries
            .iter()
            .map(|e| {
                e.get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        names.sort();
        names
    }

    #[test]
    fn indexes_flat_vst3_files_and_bundle_directories() {
        let root = tmp_dir("vst3_layouts");
        // Legacy single-file modules: the loader accepts these, so the catalog must too.
        std::fs::write(root.join("Flat.vst3"), b"").unwrap();
        std::fs::write(root.join("UPPER.VST3"), b"").unwrap();
        // A bundle directory, indexed as a whole.
        let bundle = root.join("Bundle.vst3");
        let inner = bundle.join("Contents").join("x86_64-win");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("Inner.vst3"), b"").unwrap();
        // Nested below the root, with mixed extension case.
        std::fs::create_dir_all(root.join("vendor")).unwrap();
        std::fs::write(root.join("vendor").join("Nested.Vst3"), b"").unwrap();
        // VST2 file for comparison.
        std::fs::write(root.join("Legacy.dll"), b"").unwrap();

        let names = entry_names(&collect_plugin_entries(&root));

        assert!(names.contains(&"Flat".to_string()), "{names:?}");
        assert!(names.contains(&"UPPER".to_string()), "{names:?}");
        assert!(names.contains(&"Bundle".to_string()), "{names:?}");
        assert!(names.contains(&"Nested".to_string()), "{names:?}");
        assert!(names.contains(&"Legacy".to_string()), "{names:?}");
        // A bundle is not descended into.
        assert!(!names.contains(&"Inner".to_string()), "{names:?}");
    }

    #[test]
    fn resolve_scan_dir_anchors_relative_to_working_dir_not_cwd() {
        let base = Path::new("/work");
        // Absolute dirs pass through untouched.
        assert_eq!(
            resolve_scan_dir_with(Some(base), Path::new("/abs/scenes")),
            PathBuf::from("/abs/scenes")
        );
        // Relative dirs anchor to the startup working directory; this is
        // what keeps catalog scans working after a plugin changes the
        // process CWD (regression: relative scene_dirs vanished mid-gig).
        assert_eq!(
            resolve_scan_dir_with(Some(base), Path::new("scenes/temposcene")),
            PathBuf::from("/work/scenes/temposcene")
        );
        // Without a working dir, relative dirs are left as-is.
        assert_eq!(
            resolve_scan_dir_with(None, Path::new("scenes")),
            PathBuf::from("scenes")
        );
    }

    #[test]
    fn web_plugin_id_keeps_its_existing_hash() {
        assert_eq!(web_plugin_id("a", Some("b")), "e5d29919042666b2");
        assert_eq!(
            web_plugin_id("/usr/lib/vst3/ZamComp.vst3", None),
            "0af24a0ef98791b3"
        );
        assert_eq!(web_plugin_id("a", None), opaque_id("a\0"));
    }
}
