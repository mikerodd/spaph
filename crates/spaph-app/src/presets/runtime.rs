//! Tracking of session/library presets applied to each plugin.

use super::dirs::entry_with_name;
use super::*;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub(super) struct SessionPreset {
    name: String,
    path: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub(super) struct PluginPresetRuntime {
    /// Name of the library/session preset last applied to the plugin.
    last_applied: Option<String>,
    /// Snapshot file embedded in the current session for this plugin.
    session_preset: Option<SessionPreset>,
}

pub fn session_plugin_preset(id: u32) -> Option<PresetEntry> {
    let state = preset_state().lock().unwrap();
    let preset = state.get(&id)?.session_preset.as_ref()?;
    Some(entry_with_name(preset.path.clone(), preset.name.clone()))
}

/// Name of the preset last applied to a plugin, if known.
pub(crate) fn last_applied_preset(id: u32) -> Option<String> {
    preset_state()
        .lock()
        .unwrap()
        .get(&id)
        .and_then(|state| state.last_applied.clone())
}

pub(super) fn record_last_applied(id: u32, name: &str) {
    let mut state = preset_state().lock().unwrap();
    let entry = state.entry(id).or_default();
    entry.last_applied = Some(name.to_string());
}

/// Forget a plugin's preset provenance and session snapshot (unload/pool).
pub(crate) fn clear_plugin_preset_state(id: u32) {
    preset_state().lock().unwrap().remove(&id);
}

/// After a session script runs, align runtime state with the presets it loaded.
/// Plugins that are no longer loaded are pruned; others start with no provenance
/// and then take the last `plugin preset load` entry targeting them.
pub fn apply_session_presets(script_path: &Path) {
    let entries = crate::session::session_preset_entries(script_path);
    let mut resolved = Vec::new();
    for entry in entries {
        if let Some(id) = crate::resolve_plugin(&entry.alias)
            && crate::has_plugin(id)
        {
            resolved.push((id, entry.name, entry.path));
        }
    }
    let loaded_ids = crate::all_ids();
    let mut state = preset_state().lock().unwrap();
    state.retain(|id, _| loaded_ids.contains(id));
    for runtime in state.values_mut() {
        runtime.last_applied = None;
        runtime.session_preset = None;
    }
    for (id, name, path) in resolved {
        let runtime = state.entry(id).or_default();
        runtime.session_preset = Some(SessionPreset {
            name: name.clone(),
            path,
        });
        runtime.last_applied = Some(name);
    }
}

/// After `save_session_dir` writes its snapshots, make them the active session
/// presets. Plugins without a successfully written snapshot lose the old one.
pub(crate) fn set_saved_session_presets(loaded_ids: &[u32], snapshots: &[(u32, String, PathBuf)]) {
    let mut state = preset_state().lock().unwrap();
    state.retain(|id, _| loaded_ids.contains(id));
    for runtime in state.values_mut() {
        runtime.session_preset = None;
    }
    for (id, name, path) in snapshots {
        let runtime = state.entry(*id).or_default();
        runtime.session_preset = Some(SessionPreset {
            name: name.clone(),
            path: path.clone(),
        });
    }
}
