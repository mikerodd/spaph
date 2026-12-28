//! Preset snapshots referenced by a session script.

use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPresetEntry {
    pub alias: String,
    pub name: String,
    pub path: PathBuf,
}

/// Presets loaded by a session script, paired with their `# preset:` name when
/// present or the snapshot file stem otherwise. Paths are resolved relative to
/// the script directory, so extracted session zips work too.
pub fn session_preset_entries(script_path: &Path) -> Vec<SessionPresetEntry> {
    let Ok(text) = std::fs::read_to_string(script_path) else {
        return Vec::new();
    };
    let base = script_path.parent().unwrap_or_else(|| Path::new("."));
    let mut pending: Option<String> = None;
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("# preset:") {
            let name = rest.trim();
            pending = (!name.is_empty()).then(|| name.to_string());
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parts = spaph_config::split_args(trimmed);
        let is_preset_load =
            parts.len() >= 5 && parts[0] == "plugin" && parts[1] == "preset" && parts[2] == "load";
        if !is_preset_load {
            pending = None;
            continue;
        }
        let file = PathBuf::from(&parts[4]);
        let path = if file.is_absolute() {
            file.clone()
        } else {
            base.join(&file)
        };
        let fallback = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("preset")
            .to_string();
        out.push(SessionPresetEntry {
            alias: parts[3].clone(),
            name: pending.take().unwrap_or(fallback),
            path,
        });
    }
    out
}
