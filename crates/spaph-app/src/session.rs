//! Session persistence: save/load session directories and zips.

use crate::plugins::PluginIdentity;
use crate::{AppError, AppResult};
use crate::{manager, midi_router, working_dir};
use spaph_midi_router::note_name;
use spaph_types::MidiEventFilter;
use std::path::{Path, PathBuf};

/// A preset snapshot referenced by a session script.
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

/// Validate a session name (final path component) for portability/safety.
pub fn validate_session_name(name: &Path) -> AppResult<()> {
    let final_name = name.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if final_name.is_empty() {
        return Err(AppError::invalid("session name must not be empty"));
    }
    if final_name == "." || final_name == ".." {
        return Err(AppError::invalid("invalid session name"));
    }
    for c in final_name.chars() {
        if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            return Err(AppError::invalid(format!(
                "invalid character in session name: {:?}",
                c
            )));
        }
    }
    Ok(())
}

/// Resolve a user-supplied save target (directory or zip). Absolute paths are
/// used unchanged; relative names go into the first configured `script_dirs`
/// entry, anchored to the startup working directory, so saved sessions are
/// discovered by the session catalog.
pub fn resolve_session_save_path(name: &Path) -> AppResult<PathBuf> {
    if name.is_absolute() {
        return Ok(name.to_path_buf());
    }
    let dir = crate::scripts::first_script_dir()
        .ok_or_else(|| AppError::invalid("no script directory configured"))?;
    Ok(dir.join(name))
}

/// Resolve a user-supplied load target. Keep working-directory paths working
/// (including legacy sessions saved there), then fall back to `script_dirs`.
fn resolve_session_load_path(name: &Path) -> PathBuf {
    if name.is_absolute() {
        return name.to_path_buf();
    }
    let base = working_dir()
        .cloned()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let direct = base.join(name);
    if direct.exists() {
        return direct;
    }
    for dir in crate::scripts::resolved_script_dirs() {
        let candidate = dir.join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    direct
}

/// Resolve a session name to a runnable script path, extracting zips to a temp dir.
pub fn load_session(name: &Path) -> AppResult<PathBuf> {
    validate_session_name(name)?;
    let resolved = resolve_session_load_path(name);
    if resolved.is_dir() {
        let sp = resolved.join("session.spaph");
        if !sp.exists() {
            return Err(AppError::invalid(format!(
                "no session.spaph in {}",
                resolved.display()
            )));
        }
        return Ok(sp);
    }
    let is_zip = resolved
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);
    if is_zip {
        let file = std::fs::File::open(&resolved).map_err(|e| AppError::internal(e.to_string()))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| AppError::internal(e.to_string()))?;
        let tmp = std::env::temp_dir().join(format!("spaph_session_{}", std::process::id()));
        if tmp.exists() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        std::fs::create_dir_all(&tmp).map_err(|e| AppError::internal(e.to_string()))?;
        archive
            .extract(&tmp)
            .map_err(|e| AppError::internal(e.to_string()))?;
        // session.spaph may be at tmp/session.spaph or one level deeper.
        let sp = tmp.join("session.spaph");
        if sp.exists() {
            return Ok(sp);
        }
        if let Ok(entries) = std::fs::read_dir(&tmp) {
            for e in entries.flatten() {
                let p = e.path().join("session.spaph");
                if p.exists() {
                    return Ok(p);
                }
            }
        }
        return Err(AppError::invalid("no session.spaph in zip"));
    }
    if resolved.is_file() {
        return Ok(resolved);
    }
    Err(AppError::not_found(format!(
        "session not found: {}",
        resolved.display()
    )))
}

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

/// Save the current session (plugins + connections + state).
///
/// Creates `<dir>/session.spaph` plus one preset file per plugin (`plugin_<n>.fxp` /
/// `plugin_<n>.vstpreset` depending on format). The script starts with `plugin unload all`
/// so loading it reproduces the session from a clean slate.
/// Where and how a session was saved, plus any non-fatal warnings.
pub struct SessionSaveReport {
    pub saved: PathBuf,
    pub zip: bool,
    pub warnings: Vec<String>,
}

pub fn save_session(name: &Path, force: bool) -> AppResult<SessionSaveReport> {
    validate_session_name(name)?;
    let resolved = resolve_session_save_path(name)?;
    let name = resolved.as_path();
    let is_zip = name
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);

    if is_zip {
        // Zip-only: build in a temp dir, then archive.
        let tmp = std::env::temp_dir().join(format!("spaph_session_{}", std::process::id()));
        if tmp.exists() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        std::fs::create_dir_all(&tmp).map_err(|e| AppError::internal(e.to_string()))?;
        let session_name = name
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("session")
            .to_string();
        // Reuse the directory logic by saving into tmp, then zipping tmp contents to `name`.
        let warnings = save_session_dir_named(&tmp, false, &session_name)?;
        // zip tmp -> name
        zip_directory_as(&tmp, name, &session_name)?;
        let _ = std::fs::remove_dir_all(&tmp);
        return Ok(SessionSaveReport {
            saved: name.to_path_buf(),
            zip: true,
            warnings,
        });
    }

    // Directory mode.
    if name.exists() {
        if !force {
            return Err(AppError::conflict(format!(
                "directory already exists: {} (use 'session overwrite' to replace)",
                name.display()
            )));
        }
        std::fs::remove_dir_all(name).map_err(|e| AppError::internal(e.to_string()))?;
    }
    std::fs::create_dir_all(name).map_err(|e| AppError::internal(e.to_string()))?;

    let warnings = save_session_dir(name, true)?;
    Ok(SessionSaveReport {
        saved: name.to_path_buf(),
        zip: false,
        warnings,
    })
}

/// Inner implementation that writes session.spaph + preset files into `dir`.
pub fn save_session_dir(dir: &Path, keep: bool) -> AppResult<Vec<String>> {
    let session_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    save_session_dir_named(dir, keep, &session_name)
}

fn save_session_dir_named(dir: &Path, _keep: bool, session_name: &str) -> AppResult<Vec<String>> {
    let mut warnings: Vec<String> = Vec::new();
    let mgr = manager().lock().unwrap();
    let plugins = mgr.list();
    let loaded_ids: Vec<u32> = plugins.iter().map(|p| p.id).collect();

    // Map loaded ids to the aliases used after `plugin unload all`. The same alias
    // must be used by every generated line that refers to the plugin.
    let mut id_map: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    for (i, p) in plugins.iter().enumerate() {
        let alias = p.alias.clone().unwrap_or_else(|| format!("p{}", i + 1));
        id_map.insert(p.id, alias);
    }

    // Save each plugin's state to a sidecar file, remembering which embedded
    // preset each plugin maps to for the active-session UI.
    let mut preset_lines: Vec<String> = Vec::new();
    let mut snapshots: Vec<(u32, String, PathBuf)> = Vec::new();
    for (i, p) in plugins.iter().enumerate() {
        let inst = mgr.get_instance(p.id);
        if let Some(inst) = inst {
            let ext = match p.format {
                spaph_types::PluginFormat::Vst2 => "fxp",
                spaph_types::PluginFormat::Vst3 => "vstpreset",
            };
            let stem = format!("plugin_{}", i + 1);
            let fname = format!("{}.{}", stem, ext);
            let fpath = dir.join(&fname);
            let inst = inst.lock().unwrap();
            match inst.save_preset_file(&fpath) {
                Ok(_) => {
                    let alias = &id_map[&p.id];
                    let applied = crate::presets::last_applied_preset(p.id);
                    if let Some(name) = &applied {
                        let name = name.replace(['\r', '\n'], " ");
                        preset_lines.push(format!("# preset: {}", name));
                    }
                    preset_lines.push(format!("plugin preset load \"{}\" \"{}\"", alias, fname));
                    let display_name = applied.unwrap_or(stem);
                    snapshots.push((p.id, display_name, fpath));
                }
                Err(e) => warnings.push(format!(
                    "warning: could not save state for plugin {}: {}",
                    p.id, e
                )),
            }
        }
    }

    let mut lines: Vec<String> = Vec::new();
    lines.push("# spaph: kind=session".to_string());
    lines.push(format!("# spaph: name={}", session_name.trim()));
    lines.push("plugin unload all".to_string());
    lines.push(String::new());

    for p in plugins.iter() {
        let path_str = p.path.display().to_string();
        let load_arg = match &p.class_id {
            Some(c) => format!("{},{}", path_str, c),
            None => path_str,
        };
        let session_alias = &id_map[&p.id];
        lines.push(format!(
            "plugin load \"{}\" as \"{}\"",
            load_arg, session_alias
        ));
    }

    if !preset_lines.is_empty() {
        lines.push(String::new());
        lines.extend(preset_lines);
    }

    let links = mgr.links();
    let mut link_lines: Vec<String> = Vec::new();
    for (dst, src) in &links {
        if let (Some(ns), Some(nd)) = (id_map.get(src), id_map.get(dst)) {
            link_lines.push(format!("plugin connect \"{}\" \"{}\"", ns, nd));
        }
    }
    if !link_lines.is_empty() {
        lines.push(String::new());
        lines.extend(link_lines);
    }

    let transpose = midi_router().global_transpose();
    if transpose != 0 {
        lines.push(String::new());
        lines.push(format!("midi transpose {}", transpose));
    }

    let mut midi_lines: Vec<String> = Vec::new();
    for p in &plugins {
        for c in midi_router().routes_for(p.id) {
            let nid = &id_map[&p.id];
            let mut line = format!("midi connect \"{}\" \"{}\"", c.port, nid);
            if let Some((lo, hi)) = c.note_range {
                line.push_str(&format!(" only {}-{}", note_name(lo), note_name(hi)));
            }
            if let Some(ch) = c.channel {
                line.push_str(&format!(" {}", ch));
            }
            match c.event_filter {
                MidiEventFilter::NotesOnly => line.push_str(" NOCC"),
                MidiEventFilter::CcOnly => line.push_str(" CC"),
                MidiEventFilter::All => {}
            }
            if let Some(t) = c.transpose {
                line.push_str(&format!(" transpose {}", t));
            }
            midi_lines.push(line);
        }
    }
    if !midi_lines.is_empty() {
        lines.push(String::new());
        lines.extend(midi_lines);
    }

    // Audio devices are identified by startup default (--audio-device / config), not by a
    // (possibly unstable) index or name, so the session stays portable across machines.
    let mut audio_lines: Vec<String> = Vec::new();
    for p in &plugins {
        if spaph_audio::active_ids().contains(&p.id) {
            let nid = &id_map[&p.id];
            audio_lines.push(format!("audio connect \"{}\"", nid));
        }
    }
    if !audio_lines.is_empty() {
        lines.push(String::new());
        lines.extend(audio_lines);
    }

    let mut vol_lines: Vec<String> = Vec::new();
    for p in &plugins {
        let g = mgr.get_gain(p.id).unwrap_or(1.0);
        if (g - 1.0).abs() > 1e-6 {
            let nid = &id_map[&p.id];
            vol_lines.push(format!("plugin gain \"{}\" {}", nid, g));
        }
    }
    if !vol_lines.is_empty() {
        lines.push(String::new());
        lines.extend(vol_lines);
    }

    drop(mgr);

    let script_path = dir.join("session.spaph");
    std::fs::write(&script_path, lines.join("\n") + "\n")
        .map_err(|e| AppError::internal(e.to_string()))?;
    crate::presets::set_saved_session_presets(&loaded_ids, &snapshots);

    Ok(warnings)
}

pub fn zip_directory(dir: &Path, out: &Path) -> AppResult<()> {
    let root_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session");
    zip_directory_as(dir, out, root_name)
}

fn zip_directory_as(dir: &Path, out: &Path, root_name: &str) -> AppResult<()> {
    use std::fs::{self, File};
    use std::io::{Read, Write};

    use zip::CompressionMethod;
    use zip::ZipWriter;
    use zip::write::FileOptions;

    let file = File::create(out).map_err(|e| AppError::internal(e.to_string()))?;
    let mut zw = ZipWriter::new(file);
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    zw.add_directory(format!("{}/", root_name), options)
        .map_err(|e| AppError::internal(e.to_string()))?;

    fn add_dir(
        zw: &mut ZipWriter<File>,
        base: &Path,
        prefix: &str,
        options: zip::write::FileOptions<()>,
    ) -> AppResult<()> {
        for entry in fs::read_dir(base).map_err(|e| AppError::internal(e.to_string()))? {
            let entry = entry.map_err(|e| AppError::internal(e.to_string()))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let zip_path = format!("{}{}", prefix, name);
            if path.is_dir() {
                zw.add_directory(format!("{}/", zip_path), options)
                    .map_err(|e| AppError::internal(e.to_string()))?;
                add_dir(zw, &path, &format!("{}/", zip_path), options)?;
            } else {
                let mut f = File::open(&path).map_err(|e| AppError::internal(e.to_string()))?;
                let mut buf = Vec::new();
                f.read_to_end(&mut buf)
                    .map_err(|e| AppError::internal(e.to_string()))?;
                zw.start_file(zip_path, options)
                    .map_err(|e| AppError::internal(e.to_string()))?;
                zw.write_all(&buf)
                    .map_err(|e| AppError::internal(e.to_string()))?;
            }
        }
        Ok(())
    }

    add_dir(&mut zw, dir, &format!("{}/", root_name), options)?;

    zw.finish().map_err(|e| AppError::internal(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_script(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "spaph_session_parse_{}_{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("session.spaph");
        std::fs::write(&script, text).unwrap();
        script
    }

    #[test]
    fn session_presets_read_comments_and_fall_back_to_file_stem() {
        let script = temp_script(
            "comments",
            "# spaph: kind=session\n\
             # spaph: name=Gig\n\
             plugin load \"x.so\" as \"lead\"\n\
             plugin load \"y.so\" as \"pad\"\n\
             # preset: Bass - Deep\n\
             plugin preset load \"lead\" \"plugin_1.fxp\"\n\
             plugin preset load \"pad\" \"snapshots/plugin_2.vstpreset\"\n",
        );
        let entries = session_preset_entries(&script);
        let base = script.parent().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0],
            SessionPresetEntry {
                alias: "lead".into(),
                name: "Bass - Deep".into(),
                path: base.join("plugin_1.fxp"),
            }
        );
        assert_eq!(
            entries[1],
            SessionPresetEntry {
                alias: "pad".into(),
                name: "plugin_2".into(),
                path: base.join("snapshots/plugin_2.vstpreset"),
            }
        );
        let _ = std::fs::remove_dir_all(script.parent().unwrap());
    }

    #[test]
    fn session_preset_comment_only_applies_to_the_next_command() {
        let script = temp_script(
            "stale",
            "# preset: Stale\n\
             plugin gain \"lead\" 0.5\n\
             plugin preset load \"lead\" \"plugin_1.fxp\"\n",
        );
        let entries = session_preset_entries(&script);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "plugin_1");
        let _ = std::fs::remove_dir_all(script.parent().unwrap());
    }
}
