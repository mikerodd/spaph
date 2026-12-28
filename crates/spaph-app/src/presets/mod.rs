//! Per-plugin preset file library.

use crate::{load_preset, save_preset};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

mod dirs;
mod runtime;

pub use dirs::validate_preset_name;
use dirs::{entry, plugin_and_dir, plugin_dirs, preset_extension};
use runtime::PluginPresetRuntime;
use runtime::record_last_applied;
pub use runtime::{apply_session_presets, session_plugin_preset};
pub(crate) use runtime::{
    clear_plugin_preset_state, last_applied_preset, set_saved_session_presets,
};

#[cfg(test)]
mod tests;

/// Where a loaded preset came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetSource {
    Session,
    Library,
}

impl PresetSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Library => "library",
        }
    }
}

/// A preset that was loaded into a plugin, with its source.
#[derive(Clone, Debug)]
pub struct LoadedPreset {
    pub entry: PresetEntry,
    pub source: PresetSource,
}

/// A saved preset file, linked to the plugin it was captured from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetEntry {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
}

fn preset_state() -> &'static Mutex<HashMap<u32, PluginPresetRuntime>> {
    static STATE: OnceLock<Mutex<HashMap<u32, PluginPresetRuntime>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// First configured preset directory, anchored to the working directory.
pub fn plugin_preset_dir(id: u32) -> crate::AppResult<PathBuf> {
    plugin_and_dir(id).map(|(_, dir)| dir)
}

/// Presets saved for one loaded plugin, sorted by name. Folders left by
/// other load paths (different path spellings/classes) are merged; on a
/// name clash the preferred folder's file wins.
pub fn list_plugin_presets(id: u32) -> crate::AppResult<Vec<PresetEntry>> {
    let (view, dirs) = plugin_dirs(id)?;
    let ext = preset_extension(&view)?;
    let mut out = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    for dir in &dirs {
        let mut matched_files = 0usize;
        let mut skipped: Vec<String> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let path = e.path();
                if !path.is_file() {
                    continue;
                }
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
                {
                    matched_files += 1;
                    let entry = entry(path);
                    if seen_names.insert(entry.name.to_lowercase()) {
                        out.push(entry);
                    }
                } else {
                    skipped.push(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        if dir.is_dir() {
            tracing::info!(
                "preset list: dir={} ext={} matched_files={} skipped_non_ext={:?}",
                dir.display(),
                ext,
                matched_files,
                skipped
            );
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    tracing::info!(
        "preset list: plugin #{} name={:?} format={} ext={} total={}",
        id,
        view.name,
        view.format,
        ext,
        out.len()
    );
    Ok(out)
}

/// Capture the current state of a plugin as a named preset file.
pub fn capture_plugin_preset(id: u32, name: &str) -> crate::AppResult<PresetEntry> {
    validate_preset_name(name)?;
    let name = name.trim();
    let (view, dirs) = plugin_dirs(id)?;
    let ext = preset_extension(&view)?;
    // Write into the first existing library folder, so captures join the
    // presets already saved under another load path's id.
    let dir = dirs
        .iter()
        .find(|d| d.is_dir())
        .cloned()
        .unwrap_or_else(|| dirs[0].clone());
    std::fs::create_dir_all(&dir)?;
    let wanted = format!("{}.{}", name, ext).to_lowercase();
    // Compare case-insensitively so a name saved on Linux is still a duplicate on Windows.
    let duplicate = dirs.iter().any(|d| {
        std::fs::read_dir(d)
            .map(|entries| {
                entries.flatten().any(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&wanted)
                })
            })
            .unwrap_or(false)
    });
    if duplicate {
        return Err(crate::AppError::conflict(format!(
            "preset '{}' already exists",
            name
        )));
    }
    let path = dir.join(format!("{}.{}", name, ext));
    save_preset(id, &path)?;
    Ok(entry(path))
}

/// Load a saved preset into the plugin it belongs to. The id may refer to the
/// session's embedded snapshot or to a preset in the plugin's library.
pub fn load_plugin_preset(id: u32, preset_id: &str) -> crate::AppResult<LoadedPreset> {
    if let Some(session) = session_plugin_preset(id)
        && session.id == preset_id
    {
        load_preset(id, &session.path)?;
        record_last_applied(id, &session.name);
        return Ok(LoadedPreset {
            entry: session,
            source: PresetSource::Session,
        });
    }
    let found = list_plugin_presets(id)?
        .into_iter()
        .find(|p| p.id == preset_id)
        .ok_or_else(|| crate::AppError::not_found("unknown preset"))?;
    load_preset(id, &found.path)?;
    record_last_applied(id, &found.name);
    Ok(LoadedPreset {
        entry: found,
        source: PresetSource::Library,
    })
}
