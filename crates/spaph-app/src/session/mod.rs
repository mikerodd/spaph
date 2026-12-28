//! Session persistence: save/load session directories and zips.

use crate::plugins::PluginIdentity;
use crate::{AppError, AppResult};
use crate::{manager, midi_router, working_dir};
use spaph_midi_router::note_name;
use spaph_types::MidiEventFilter;
use std::path::{Path, PathBuf};

mod load;
mod preset_entries;

use load::fresh_session_temp_dir;
pub(super) use load::resolve_session_save_path;
pub use load::{load_session, validate_session_name};
mod save;

pub use preset_entries::{SessionPresetEntry, session_preset_entries};

pub use save::{SessionSaveReport, save_session, save_session_dir, zip_directory};

#[cfg(test)]
mod tests;

/// Resolve a session for loading and enforce the active-scene allow-list.
pub fn prepare_session_load(name: &Path) -> AppResult<PathBuf> {
    let script = load_session(name)?;
    if crate::scene().is_active() {
        let canon = std::fs::canonicalize(&script).unwrap_or_else(|_| script.clone());
        let allowed = crate::scene().sessions().iter().any(|s| s == &canon);
        if !allowed {
            return Err(AppError::conflict("session is not part of active scene"));
        }
    }
    Ok(script)
}

/// Resolve a catalog entry for loading. Refuses entries that are not loadable now.
pub fn prepare_session_entry(entry: &crate::sessions::SessionEntry) -> AppResult<PathBuf> {
    if !entry.loadable {
        return Err(AppError::conflict(
            entry
                .reason
                .clone()
                .unwrap_or_else(|| "session is not loadable".to_string()),
        ));
    }
    prepare_session_load(&entry.path)
}

/// Finish a session load after its script ran: record preset provenance,
/// normalize legacy aliases and mark the active session.
pub fn complete_session_load(script: &Path) {
    crate::presets::apply_session_presets(script);
    crate::plugin::normalize_plugin_aliases();
    crate::sessions::mark_session_loaded(script);
}

pub fn collect_plugins_from_session(path: &Path) -> AppResult<Vec<PluginIdentity>> {
    let text = std::fs::read_to_string(path).map_err(|e| AppError::internal(e.to_string()))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let parts = spaph_config::split_args(line);
        if parts.len() >= 3 && parts[0] == "plugin" && parts[1] == "load" {
            let raw = parts[2].as_str();
            let (path_str, class_id) = match raw.split_once(',') {
                Some((p, c)) => (p.to_string(), Some(c.to_string())),
                None => (raw.to_string(), None),
            };
            let p = PathBuf::from(&path_str);
            let p = if p.is_absolute() {
                p
            } else {
                path.parent().unwrap_or(Path::new(".")).join(p)
            };
            out.push(PluginIdentity { path: p, class_id });
        }
    }
    Ok(out)
}
