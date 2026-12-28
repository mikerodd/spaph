//! Plugin index, favorites, and persisted defaults shared by the CLI and web API.

use crate::{AppError, AppResult, config, config_path, plugin_index_path, state_dir, working_dir};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

mod index;
mod scan;

pub use index::{fav_add, fav_list, fav_remove, list_available, resolve_plugin_ref, scan_presets};

#[cfg(test)]
use scan::collect_plugin_entries;
pub use scan::{ScanReport, scan_plugins};

/// Stable, deterministic opaque id for a string. Not a security mechanism.
pub fn opaque_id(seed: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

/// Resolve a path against the startup working directory (the single anchor
/// for config-declared paths). Never uses the process CWD — a loaded plugin
/// may have changed it.
pub fn resolve_working_path(dir: &Path) -> PathBuf {
    spaph_config::resolve_working_path(dir, working_dir().map(|p| p.as_path()))
}

/// Resolve a configured scan directory (plugin/scene dirs).
pub(crate) fn resolve_scan_dir(dir: &Path) -> PathBuf {
    resolve_working_path(dir)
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

/// First index entry whose `name` matches case-insensitively.
pub fn find_index_entry_by_name(name: &str) -> Option<serde_json::Value> {
    read_plugin_index().into_iter().find(|e| {
        e.get("name")
            .and_then(|v| v.as_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    })
}

/// Write `value` as pretty JSON under the state directory, creating it first.
fn write_state_json(path: &Path, value: &serde_json::Value) -> AppResult<()> {
    std::fs::create_dir_all(state_dir()).map_err(|e| {
        AppError::internal(format!(
            "cannot create state directory {}: {}",
            state_dir().display(),
            e
        ))
    })?;
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap())
        .map_err(|e| AppError::internal(e.to_string()))
}

/// Recursively collect files under `dir` for which `keep` returns true.
pub(crate) fn walk_files(dir: &Path, out: &mut Vec<PathBuf>, keep: &dyn Fn(&Path) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, out, keep);
        } else if keep(&path) {
            out.push(path);
        }
    }
}

/// Scan `dirs` recursively for files matching `keep`, deduplicated by
/// canonical path and sorted by path. Shared by the scene/script catalogs.
pub(crate) fn scan_files<F: Fn(&Path) -> bool>(dirs: &[PathBuf], keep: F) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for dir in dirs {
        walk_files(&spaph_config::expand_home(dir), &mut files, &keep);
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for path in files {
        let canonical = std::fs::canonicalize(&path).unwrap_or(path);
        if seen.insert(canonical.clone()) {
            out.push(canonical);
        }
    }
    out.sort();
    out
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
    write_state_json(&fav_file_path(), &index)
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

#[cfg(test)]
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
            spaph_config::resolve_working_path(Path::new("/abs/scenes"), Some(base)),
            PathBuf::from("/abs/scenes")
        );
        // Relative dirs anchor to the startup working directory; this is
        // what keeps catalog scans working after a plugin changes the
        // process CWD (regression: relative scene_dirs vanished mid-gig).
        assert_eq!(
            spaph_config::resolve_working_path(Path::new("scenes/temposcene"), Some(base)),
            PathBuf::from("/work/scenes/temposcene")
        );
        // Without a working dir, relative dirs are left as-is.
        assert_eq!(
            spaph_config::resolve_working_path(Path::new("scenes"), None),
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
