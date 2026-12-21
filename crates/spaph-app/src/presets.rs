//! Per-plugin preset file library.

use crate::{PluginView, config, load_preset, opaque_id, plugin_view, save_preset, working_dir};
use std::path::PathBuf;

/// A saved preset file, linked to the plugin it was captured from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetEntry {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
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

fn entry(path: PathBuf) -> PresetEntry {
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("preset")
        .to_string();
    PresetEntry {
        id: opaque_id(&path.to_string_lossy()),
        name,
        path,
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

/// Load a saved preset into the plugin it belongs to.
pub fn load_plugin_preset(id: u32, preset_id: &str) -> Result<PresetEntry, PresetError> {
    let found = list_plugin_presets(id)?
        .into_iter()
        .find(|p| p.id == preset_id)
        .ok_or_else(|| PresetError::NotFound("unknown preset".into()))?;
    load_preset(id, &found.path)?;
    Ok(found)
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
