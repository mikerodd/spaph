//! Scanning plugin directories into the plugin index.

use super::*;

/// Result of rescanning the plugin directories.
pub struct ScanReport {
    pub lines: Vec<String>,
    pub warning: Option<String>,
    /// Number of plugin entries written to the index.
    pub count: usize,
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
pub(super) fn push_vst3_entries(path: &Path, entries: &mut Vec<serde_json::Value>) {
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

/// Index one simple (class-id-less) module found at `path` under `format`.
pub(super) fn push_simple_entry(entries: &mut Vec<serde_json::Value>, path: &Path, format: &str) {
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let path = path.display().to_string();
    entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": name, "format": format, "path": path}));
}

/// Walk a plugin root and index every VST2/VST3/LV2 module found.
///
/// VST3 modules are indexed whether they are bundle directories or flat files:
/// the loader accepts both layouts (`spaph_vst3::Vst3Factory::can_load`), so the
/// catalog must too. A bundle is indexed as a whole and not descended into.
pub(super) fn collect_plugin_entries(root: &Path) -> Vec<serde_json::Value> {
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
                    "lv2" => push_simple_entry(&mut entries, &p, "LV2"),
                    _ => stack.push(p),
                }
            } else {
                match extension_lower(&p).as_str() {
                    "vst3" => push_vst3_entries(&p, &mut entries),
                    "so" | "dll" | "vst" => push_simple_entry(&mut entries, &p, "VST2"),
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
            count: 0,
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
    let count = entries.len();
    let index = serde_json::json!({"version": 1, "entries": entries});
    write_state_json(&plugin_index_path(), &index)?;
    lines.push(format!(
        "Scanned {} plugins -> {}",
        count,
        plugin_index_path().display()
    ));
    Ok(ScanReport {
        lines,
        warning: None,
        count,
    })
}
