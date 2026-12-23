//! Per-plugin preset file library.

use crate::{PluginView, config, load_preset, opaque_id, plugin_view, save_preset, working_dir};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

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

/// The snapshot embedded in the current session, when one is known.
#[derive(Clone, Debug)]
struct SessionPreset {
    name: String,
    path: PathBuf,
}

#[derive(Clone, Debug, Default)]
struct PluginPresetRuntime {
    /// Name of the library/session preset last applied to the plugin.
    last_applied: Option<String>,
    /// Snapshot file embedded in the current session for this plugin.
    session_preset: Option<SessionPreset>,
}

fn preset_state() -> &'static Mutex<HashMap<u32, PluginPresetRuntime>> {
    static STATE: OnceLock<Mutex<HashMap<u32, PluginPresetRuntime>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Why a preset operation failed.
#[derive(Debug)]
pub enum PresetError {
    NotFound(String),
    Duplicate(String),
    NoPresetDir,
    UnsupportedFormat(String),
    InvalidName(String),
    Plugin(String),
    Io(String),
}

impl std::fmt::Display for PresetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(m) => write!(f, "{}", m),
            Self::Duplicate(m) => write!(f, "{}", m),
            Self::NoPresetDir => write!(f, "no preset directory configured"),
            Self::UnsupportedFormat(m) => write!(f, "preset files are not supported for {}", m),
            Self::InvalidName(m) => write!(f, "{}", m),
            Self::Plugin(m) => write!(f, "{}", m),
            Self::Io(m) => write!(f, "{}", m),
        }
    }
}

impl std::error::Error for PresetError {}

impl From<std::io::Error> for PresetError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

impl From<spaph_types::SpaphError> for PresetError {
    fn from(e: spaph_types::SpaphError) -> Self {
        Self::Plugin(e.to_string())
    }
}

impl From<String> for PresetError {
    fn from(e: String) -> Self {
        Self::Plugin(e)
    }
}

/// First configured preset directory, anchored to the working directory.
fn preset_root() -> Result<PathBuf, PresetError> {
    let dir = config()
        .read()
        .ok()
        .and_then(|cfg| cfg.preset_dirs.first().cloned())
        .ok_or(PresetError::NoPresetDir)?;
    let dir = spaph_config::expand_home(&dir);
    Ok(if dir.is_absolute() {
        dir
    } else {
        working_dir().map(|w| w.join(&dir)).unwrap_or(dir)
    })
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "plugin".to_string()
    } else {
        out
    }
}

/// Folder holding one plugin's presets: readable name plus the stable plugin id.
fn folder_name(plugin_name: &str, plugin_id: &str) -> String {
    format!("{}-{}", slug(plugin_name), plugin_id)
}

fn extension(format: &str) -> Option<&'static str> {
    match format.to_ascii_lowercase().as_str() {
        "vst2" => Some("fxp"),
        "vst3" => Some("vstpreset"),
        _ => None,
    }
}

fn entry_with_name(path: PathBuf, name: String) -> PresetEntry {
    PresetEntry {
        id: opaque_id(&path.to_string_lossy()),
        name,
        path,
    }
}

fn entry(path: PathBuf) -> PresetEntry {
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("preset")
        .to_string();
    entry_with_name(path, name)
}

/// The snapshot embedded in the current session for this plugin, if any.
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

fn record_last_applied(id: u32, name: &str) {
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
        if let Some(id) = crate::resolve_plugin(&entry.alias) {
            if crate::has_plugin(id) {
                resolved.push((id, entry.name, entry.path));
            }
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

/// Validate a user-supplied preset name (used as the file stem).
pub fn validate_preset_name(name: &str) -> Result<(), PresetError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(PresetError::InvalidName("preset name is required".into()));
    }
    if name == "." || name == ".." || name.ends_with('.') {
        return Err(PresetError::InvalidName(format!(
            "invalid preset name: {:?}",
            name
        )));
    }
    if let Some(c) = name.chars().find(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err(PresetError::InvalidName(format!(
            "invalid character in preset name: {:?}",
            c
        )));
    }
    if name.chars().count() > 80 {
        return Err(PresetError::InvalidName(
            "preset name is too long (max 80 characters)".into(),
        ));
    }
    // Windows reserves device names even with an extension ("aux.fxp").
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    if reserved {
        return Err(PresetError::InvalidName(format!(
            "reserved device name on Windows: {:?}",
            name
        )));
    }
    Ok(())
}

fn plugin_and_dir(id: u32) -> Result<(PluginView, PathBuf), PresetError> {
    let view = plugin_view(id)
        .ok_or_else(|| PresetError::NotFound(format!("no plugin with id {}", id)))?;
    let dir = preset_root()?.join(folder_name(&view.name, &view.plugin_id));
    Ok((view, dir))
}

/// Directory holding the presets of one loaded plugin.
pub fn plugin_preset_dir(id: u32) -> Result<PathBuf, PresetError> {
    plugin_and_dir(id).map(|(_, dir)| dir)
}

/// Presets saved for one loaded plugin, sorted by name.
pub fn list_plugin_presets(id: u32) -> Result<Vec<PresetEntry>, PresetError> {
    let (view, dir) = plugin_and_dir(id)?;
    let ext = extension(&view.format)
        .ok_or_else(|| PresetError::UnsupportedFormat(view.format.clone()))?;
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let path = e.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            {
                out.push(entry(path));
            }
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(out)
}

/// Capture the current state of a plugin as a named preset file.
pub fn capture_plugin_preset(id: u32, name: &str) -> Result<PresetEntry, PresetError> {
    validate_preset_name(name)?;
    let name = name.trim();
    let (view, dir) = plugin_and_dir(id)?;
    let ext = extension(&view.format)
        .ok_or_else(|| PresetError::UnsupportedFormat(view.format.clone()))?;
    std::fs::create_dir_all(&dir)?;
    let wanted = format!("{}.{}", name, ext).to_lowercase();
    // Compare case-insensitively so a name saved on Linux is still a duplicate on Windows.
    let duplicate = std::fs::read_dir(&dir)
        .map(|entries| {
            entries.flatten().any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&wanted)
            })
        })
        .unwrap_or(false);
    if duplicate {
        return Err(PresetError::Duplicate(format!(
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
pub fn load_plugin_preset(id: u32, preset_id: &str) -> Result<LoadedPreset, PresetError> {
    if let Some(session) = session_plugin_preset(id) {
        if session.id == preset_id {
            load_preset(id, &session.path)?;
            record_last_applied(id, &session.name);
            return Ok(LoadedPreset {
                entry: session,
                source: PresetSource::Session,
            });
        }
    }
    let found = list_plugin_presets(id)?
        .into_iter()
        .find(|p| p.id == preset_id)
        .ok_or_else(|| PresetError::NotFound("unknown preset".into()))?;
    load_preset(id, &found.path)?;
    record_last_applied(id, &found.name);
    Ok(LoadedPreset {
        entry: found,
        source: PresetSource::Library,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_name_is_readable_and_unique() {
        assert_eq!(
            folder_name("Dexed", "a1b2c3d4e5f60708"),
            "dexed-a1b2c3d4e5f60708"
        );
        assert_eq!(folder_name("My Plug-in 2", "ffff"), "my-plug-in-2-ffff");
        assert_eq!(folder_name("???", "abcd"), "plugin-abcd");
    }

    #[test]
    fn extension_depends_on_format() {
        assert_eq!(extension("Vst2"), Some("fxp"));
        assert_eq!(extension("VST3"), Some("vstpreset"));
        assert_eq!(extension("lv2"), None);
    }

    #[test]
    fn preset_names_are_validated() {
        assert!(validate_preset_name("Bass - Deep").is_ok());
        assert!(validate_preset_name("  Pad  ").is_ok());
        for bad in [
            "",
            "   ",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a:b",
            "a?b",
            "trailing.",
            "CON",
            "aux.fxp",
        ] {
            assert!(
                validate_preset_name(bad).is_err(),
                "{:?} should be rejected",
                bad
            );
        }
    }
}
