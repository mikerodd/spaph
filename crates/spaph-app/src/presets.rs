//! Per-plugin preset file library.

use crate::{
    PluginView, config, load_preset, opaque_id, plugin_view, read_plugin_index, save_preset,
    web_plugin_id, working_dir,
};
use std::collections::{HashMap, HashSet};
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

/// First configured preset directory, anchored to the working directory.
fn preset_root() -> crate::AppResult<PathBuf> {
    let dir = config()
        .read()
        .ok()
        .and_then(|cfg| cfg.preset_dirs.first().cloned())
        .ok_or_else(|| crate::AppError::invalid("no preset directory configured"))?;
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

/// Validate a user-supplied preset name (used as the file stem).
pub fn validate_preset_name(name: &str) -> crate::AppResult<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(crate::AppError::invalid("preset name is required"));
    }
    if name == "." || name == ".." || name.ends_with('.') {
        return Err(crate::AppError::invalid(format!(
            "invalid preset name: {:?}",
            name
        )));
    }
    if let Some(c) = name.chars().find(|c| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err(crate::AppError::invalid(format!(
            "invalid character in preset name: {:?}",
            c
        )));
    }
    if name.chars().count() > 80 {
        return Err(crate::AppError::invalid(
            "preset name is too long (max 80 characters)",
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
        return Err(crate::AppError::invalid(format!(
            "reserved device name on Windows: {:?}",
            name
        )));
    }
    Ok(())
}

/// Whether `path` uses Windows form (drive letter or UNC), where separator
/// and case differences do not denote a different file.
fn is_windows_path(path: &str) -> bool {
    let b = path.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || path.starts_with("\\\\")
}

fn normalize_separators(path: &str) -> String {
    if is_windows_path(path) {
        path.replace('\\', "/")
    } else {
        path.to_string()
    }
}

fn drive_case(path: &str, upper: bool) -> String {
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
fn path_key_variants(raw: &str) -> Vec<String> {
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

fn same_plugin_path(a: &str, b: &str) -> bool {
    let (na, nb) = (normalize_separators(a), normalize_separators(b));
    na == nb || ((is_windows_path(a) || is_windows_path(b)) && na.eq_ignore_ascii_case(&nb))
}

/// Stored catalog ids for index entries naming the same plugin file as
/// `raw`, entries for the loaded class first.
fn index_plugin_ids(raw: &str, class_id: Option<&str>) -> Vec<String> {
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
fn candidate_plugin_ids(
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

/// Whether a preset-root entry name is a library folder for this plugin
/// name: `<slug>-<16 hex id>`. The trailing-dash-plus-hex check keeps
/// `ob-xd-…` folders from matching an `ob-xd-3-…` plugin (and vice versa).
fn folder_matches_slug(dir_name: &str, plugin_name: &str) -> bool {
    let Some(rest) = dir_name.strip_prefix(&format!("{}-", slug(plugin_name))) else {
        return false;
    };
    rest.len() == 16 && rest.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Every library folder this plugin's presets may live in, in preference
/// order (current-load id first). Folders whose id no path spelling
/// reproduces (e.g. a scan root spelled `VstPlugins` where the tool path
/// said `VSTPlugins`) are appended by slug match, so their presets stay
/// visible regardless of how the id was derived.
fn plugin_dirs(id: u32) -> crate::AppResult<(PluginView, Vec<PathBuf>)> {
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
        let index_ids = index_plugin_ids(&raw, summary.class_id.as_deref());
        ids = candidate_plugin_ids(
            &view.plugin_id,
            &raw,
            summary.class_id.as_deref(),
            &index_ids,
        );
    }
    let mut seen = HashSet::new();
    let mut dirs: Vec<PathBuf> = ids
        .into_iter()
        .filter(|i| seen.insert(i.clone()))
        .map(|i| root.join(folder_name(&view.name, &i)))
        .collect();
    if let Ok(entries) = std::fs::read_dir(&root) {
        let mut extra: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.file_name()
                        .is_some_and(|n| folder_matches_slug(&n.to_string_lossy(), &view.name))
            })
            .collect();
        extra.sort();
        for dir in extra {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    Ok((view, dirs))
}

fn plugin_and_dir(id: u32) -> crate::AppResult<(PluginView, PathBuf)> {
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

/// Directory holding the presets of one loaded plugin.
pub fn plugin_preset_dir(id: u32) -> crate::AppResult<PathBuf> {
    plugin_and_dir(id).map(|(_, dir)| dir)
}

/// Presets saved for one loaded plugin, sorted by name. Folders left by
/// other load paths (different path spellings/classes) are merged; on a
/// name clash the preferred folder's file wins.
pub fn list_plugin_presets(id: u32) -> crate::AppResult<Vec<PresetEntry>> {
    let (view, dirs) = plugin_dirs(id)?;
    let ext = extension(&view.format).ok_or_else(|| {
        crate::AppError::invalid(format!(
            "preset files are not supported for {}",
            view.format
        ))
    })?;
    let mut out = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    for dir in &dirs {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let path = e.path();
                if path.is_file()
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
                {
                    let entry = entry(path);
                    if seen_names.insert(entry.name.to_lowercase()) {
                        out.push(entry);
                    }
                }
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
pub fn capture_plugin_preset(id: u32, name: &str) -> crate::AppResult<PresetEntry> {
    validate_preset_name(name)?;
    let name = name.trim();
    let (view, dirs) = plugin_dirs(id)?;
    let ext = extension(&view.format).ok_or_else(|| {
        crate::AppError::invalid(format!(
            "preset files are not supported for {}",
            view.format
        ))
    })?;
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
    fn candidate_ids_cover_other_load_path_spellings() {
        // Catalog load (backslash path, stored id) must still find presets
        // captured from a session/tool load (forward-slash path).
        let catalog_path = "C:\\Program Files\\VSTPlugins\\Pianoteq 8.dll";
        let catalog_id = web_plugin_id(catalog_path, None);
        let ids = candidate_plugin_ids(
            &catalog_id,
            catalog_path,
            None,
            std::slice::from_ref(&catalog_id),
        );
        assert!(ids.contains(&web_plugin_id(
            "C:/Program Files/VSTPlugins/Pianoteq 8.dll",
            None
        )));
        assert_eq!(ids[0], catalog_id);
        // Lowercase-drive tool path (no class) is found from a catalog load
        // with a class id.
        let ids = candidate_plugin_ids(
            "catalogid",
            "C:\\Program Files\\Common Files\\VST3\\sforzando.vst3",
            Some("class-1"),
            &[],
        );
        assert!(ids.contains(&web_plugin_id(
            "c:/Program Files/Common Files/VST3/sforzando.vst3",
            None
        )));
        // Unix paths get no case folding.
        assert_eq!(
            path_key_variants("/opt/VST/Foo.dll"),
            vec!["/opt/VST/Foo.dll".to_string()]
        );
        assert!(same_plugin_path(
            "C:\\Program Files\\X.dll",
            "c:/program files/x.dll"
        ));
        assert!(!same_plugin_path("/opt/A.dll", "/opt/a.dll"));
    }

    #[test]
    fn folder_matches_slug_checks_the_id_suffix() {
        assert!(folder_matches_slug(
            "pianoteq-8-8d5aed253f475978",
            "Pianoteq 8"
        ));
        assert!(folder_matches_slug("ob-xd-0123456789abcdef", "OB-Xd"));
        // A longer plugin name sharing the slug prefix must not match.
        assert!(!folder_matches_slug("ob-xd-3-0123456789abcdef", "OB-Xd"));
        assert!(!folder_matches_slug("ob-xd-0123456789abcdef", "OB-Xd 3"));
        assert!(!folder_matches_slug("pianoteq-8-xyz", "Pianoteq 8"));
        assert!(!folder_matches_slug(" dexed-0123456789abcdef", "Dexed"));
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
