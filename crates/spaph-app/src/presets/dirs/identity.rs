//! Mapping a loaded plugin to its preset folders across load paths.

use super::names::preset_root;
use super::*;
use crate::{PluginView, plugin_view, read_plugin_index, web_plugin_id};
use std::collections::HashSet;
use std::path::PathBuf;

/// Whether `path` uses Windows form (drive letter or UNC), where separator
/// and case differences do not denote a different file.
pub(crate) fn is_windows_path(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || path.starts_with("\\\\")
}

pub(crate) fn normalize_separators(path: &str) -> String {
    if is_windows_path(path) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

pub(crate) fn drive_case(path: &str, upper: bool) -> String {
    let mut chars: Vec<char> = path.chars().collect();
    if chars.len() >= 2 && chars[1] == ':' && chars[0].is_ascii_alphabetic() {
        chars[0] = if upper {
            chars[0].to_ascii_uppercase()
        } else {
            chars[0].to_ascii_lowercase()
        };
    }
    chars.into_iter().collect()
}

/// Spellings of the same plugin path under which presets may already have
/// been captured: separator-unified, drive-letter case variants, full
/// lowercase (Windows paths are case-insensitive), and the raw string.
pub(crate) fn path_key_variants(raw: &str) -> Vec<String> {
    let norm = normalize_separators(raw);
    let mut variants = vec![norm.clone()];
    if is_windows_path(raw) {
        variants.push(drive_case(&norm, true));
        variants.push(drive_case(&norm, false));
        variants.push(norm.to_lowercase());
    }
    variants.push(raw.to_string());
    let mut seen = HashSet::new();
    variants.retain(|v| seen.insert(v.clone()));
    variants
}

pub(crate) fn same_plugin_path(a: &str, b: &str) -> bool {
    let (na, nb) = (normalize_separators(a), normalize_separators(b));
    na == nb || ((is_windows_path(a) || is_windows_path(b)) && na.eq_ignore_ascii_case(&nb))
}

/// Stored catalog ids for index entries naming the same plugin file as
/// `raw`, entries for the loaded class first.
pub(crate) fn index_plugin_ids(raw: &str, class_id: Option<&str>) -> Vec<String> {
    let mut entries: Vec<(bool, String)> = Vec::new();
    for e in read_plugin_index() {
        let Some(path) = e.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        if !same_plugin_path(path, raw) {
            continue;
        }
        let Some(web_id) = e.get("web_id").and_then(|v| v.as_str()) else {
            continue;
        };
        let entry_class = e.get("class_id").and_then(|v| v.as_str());
        entries.push((entry_class == class_id, web_id.to_string()));
    }
    entries.sort_by_key(|(matching, _)| !*matching);
    entries.into_iter().map(|(_, id)| id).collect()
}

/// Plugin ids under which this plugin's presets may already live, in
/// preference order: the id for the current load, then ids derived from
/// path-spelling variants (with and without the VST3 class), then stored
/// catalog ids. The same file loaded from a session script
/// (`C:/...dll`) and from the catalog (`C:\...dll`) hashes differently;
/// merging these folders keeps presets captured either way visible.
pub(crate) fn candidate_plugin_ids(
    primary: &str,
    raw_path: &str,
    class_id: Option<&str>,
    index_ids: &[String],
) -> Vec<String> {
    let mut out: Vec<String> = vec![primary.to_string()];
    let mut push = |id: String| {
        if !out.contains(&id) {
            out.push(id);
        }
    };
    for variant in path_key_variants(raw_path) {
        push(web_plugin_id(&variant, class_id));
        push(web_plugin_id(&variant, None));
    }
    for id in index_ids {
        push(id.clone());
    }
    out
}

/// Every library folder this plugin's presets may live in, in preference
/// order (current-load id first). Folders are strictly per plugin path:
/// the VST2 and VST3 builds of a plugin have different paths (and preset
/// formats), so their libraries never merge.
pub(crate) fn plugin_dirs(id: u32) -> crate::AppResult<(PluginView, Vec<PathBuf>)> {
    let view = plugin_view(id)
        .ok_or_else(|| crate::AppError::not_found(format!("no plugin with id {}", id)))?;
    let root = preset_root()?;
    let mut ids = vec![view.plugin_id.clone()];
    if let Some(summary) = crate::manager()
        .lock()
        .unwrap()
        .list()
        .into_iter()
        .find(|s| s.id == id)
    {
        let raw = summary.path.to_string_lossy().into_owned();
        tracing::info!(
            "preset dirs: plugin #{} name={:?} format={} plugin_id={} path={} class_id={:?}",
            id,
            view.name,
            view.format,
            view.plugin_id,
            raw,
            summary.class_id.as_deref()
        );
        let index_ids = index_plugin_ids(&raw, summary.class_id.as_deref());
        ids = candidate_plugin_ids(
            &view.plugin_id,
            &raw,
            summary.class_id.as_deref(),
            &index_ids,
        );
    }
    let mut seen = HashSet::new();
    let dirs: Vec<PathBuf> = ids
        .into_iter()
        .filter(|i| seen.insert(i.clone()))
        .map(|i| root.join(folder_name(&view.name, &i)))
        .collect();
    tracing::info!(
        "preset dirs: root={} checked={} existing={:?}",
        root.display(),
        dirs.len(),
        dirs.iter().filter(|d| d.is_dir()).collect::<Vec<_>>()
    );
    Ok((view, dirs))
}

pub(crate) fn plugin_and_dir(id: u32) -> crate::AppResult<(PluginView, PathBuf)> {
    let (view, dirs) = plugin_dirs(id)?;
    // Write to the first folder that already holds presets, so captures
    // join the existing library instead of starting a second one.
    let dir = dirs
        .iter()
        .find(|d| d.is_dir())
        .cloned()
        .unwrap_or_else(|| dirs[0].clone());
    Ok((view, dir))
}
