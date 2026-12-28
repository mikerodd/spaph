//! Saving sessions: writing the session directory and zipping it.

use super::*;

mod zipout;

pub use zipout::zip_directory;
use zipout::zip_directory_as;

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
        let tmp = fresh_session_temp_dir()?;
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
