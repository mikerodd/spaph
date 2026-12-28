//! Preset folder naming and file-extension rules.

use crate::presets::PresetEntry;
use crate::{PluginView, config, opaque_id};
use std::path::PathBuf;

pub(crate) fn preset_root() -> crate::AppResult<PathBuf> {
    let dir = config()
        .read()
        .ok()
        .and_then(|cfg| cfg.preset_dirs.first().cloned())
        .ok_or_else(|| crate::AppError::invalid("no preset directory configured"))?;
    Ok(crate::catalog::resolve_working_path(&dir))
}

pub(crate) fn slug(name: &str) -> String {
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
pub(crate) fn folder_name(plugin_name: &str, plugin_id: &str) -> String {
    format!("{}-{}", slug(plugin_name), plugin_id)
}

pub(crate) fn extension(format: &str) -> Option<&'static str> {
    match format.to_ascii_lowercase().as_str() {
        "vst2" => Some("fxp"),
        "vst3" => Some("vstpreset"),
        _ => None,
    }
}

/// Preset-file extension for a plugin's format, or the standard error.
pub(crate) fn preset_extension(view: &PluginView) -> crate::AppResult<&'static str> {
    extension(&view.format).ok_or_else(|| {
        crate::AppError::invalid(format!(
            "preset files are not supported for {}",
            view.format
        ))
    })
}

pub(crate) fn entry_with_name(path: PathBuf, name: String) -> PresetEntry {
    PresetEntry {
        id: opaque_id(&path.to_string_lossy()),
        name,
        path,
    }
}

pub(crate) fn entry(path: PathBuf) -> PresetEntry {
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("preset")
        .to_string();
    entry_with_name(path, name)
}

/// The snapshot embedded in the current session for this plugin, if any.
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
