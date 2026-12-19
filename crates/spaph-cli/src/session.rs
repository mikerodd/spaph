//! Session and scene file persistence.

use crate::*;

/// Validate a session name (final path component) for portability/safety.
pub(crate) fn validate_session_name(name: &Path) -> Result<()> {
    let final_name = name.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if final_name.is_empty() {
        return Err(SpaphError::Plugin("session name must not be empty".into()));
    }
    if final_name == "." || final_name == ".." {
        return Err(SpaphError::Plugin("invalid session name".into()));
    }
    for c in final_name.chars() {
        if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            return Err(SpaphError::Plugin(format!(
                "invalid character in session name: {:?}",
                c
            )));
        }
    }
    Ok(())
}

/// Resolve a session name to a runnable script path, extracting zips to a temp dir.
pub(crate) fn load_session(name: &Path) -> Result<PathBuf> {
    validate_session_name(name)?;
    let resolved = if name.is_absolute() {
        name.to_path_buf()
    } else {
        state::app()
            .working_dir()
            .cloned()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
            .join(name)
    };
    if resolved.is_dir() {
        let sp = resolved.join("session.spaph");
        if !sp.exists() {
            return Err(SpaphError::Plugin(format!(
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
        let file = std::fs::File::open(&resolved).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        let tmp = std::env::temp_dir().join(format!("spaph_session_{}", std::process::id()));
        if tmp.exists() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        std::fs::create_dir_all(&tmp).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        archive
            .extract(&tmp)
            .map_err(|e| SpaphError::Plugin(e.to_string()))?;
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
        return Err(SpaphError::Plugin("no session.spaph in zip".into()));
    }
    if resolved.is_file() {
        return Ok(resolved);
    }
    Err(SpaphError::Plugin(format!(
        "session not found: {}",
        resolved.display()
    )))
}

pub(crate) fn collect_plugins_from_session(path: &Path) -> Result<Vec<PluginIdentity>> {
    let text = std::fs::read_to_string(path).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let parts = split_args(line);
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
            out.push(PluginIdentity {
                path: p,
                class_id,
            });
        }
    }
    Ok(out)
}

/// Save the current session (plugins + connections + state).
///
/// Creates `<dir>/session.spaph` plus one preset file per plugin (`plugin_<n>.fxp` /
/// `plugin_<n>.vstpreset` depending on format). The script starts with `plugin unload all`
/// so loading it reproduces the session from a clean slate.
pub(crate) fn save_session(name: &Path, force: bool) -> Result<OutputBuffer> {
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
        std::fs::create_dir_all(&tmp).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        // Reuse the directory logic by saving into tmp, then zipping tmp contents to `name`.
        let mut out = save_session_dir(&tmp, false)?;
        // zip tmp -> name
        zip_directory(&tmp, name)?;
        let _ = std::fs::remove_dir_all(&tmp);
        out.line(format!("session saved: {} (zip)", name.display()));
        return Ok(out);
    }

    // Directory mode.
    if name.exists() {
        if !force {
            return Err(SpaphError::Plugin(format!(
                "directory already exists: {} (use 'session overwrite' to replace)",
                name.display()
            )));
        }
        std::fs::remove_dir_all(name).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    }
    std::fs::create_dir_all(name).map_err(|e| SpaphError::Plugin(e.to_string()))?;

    let mut out = save_session_dir(name, true)?;
    out.line(format!("session saved: {}", name.display()));
    Ok(out)
}

/// Inner implementation that writes session.spaph + preset files into `dir`.
pub(crate) fn save_session_dir(dir: &Path, _keep: bool) -> Result<OutputBuffer> {
    let mut out = OutputBuffer::default();
    let mgr = manager().lock().unwrap();
    let plugins = mgr.list();

    // Map old (session) ids to aliases used after `plugin unload all`.
    let mut id_map: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    for (i, p) in plugins.iter().enumerate() {
        id_map.insert(p.id, format!("p{}", i + 1));
    }

    // Save each plugin's state to a sidecar file.
    let mut preset_lines: Vec<String> = Vec::new();
    for (i, p) in plugins.iter().enumerate() {
        let inst = mgr.get_instance(p.id);
        if let Some(inst) = inst {
            let ext = match p.format {
                spaph_types::PluginFormat::Vst2 => "fxp",
                spaph_types::PluginFormat::Vst3 => "vstpreset",
            };
            let fname = format!("plugin_{}.{}", i + 1, ext);
            let fpath = dir.join(&fname);
            let inst = inst.lock().unwrap();
            match inst.save_preset_file(&fpath) {
                Ok(_) => {
                    preset_lines.push(format!("plugin preset load \"p{}\" \"{}\"", i + 1, fname))
                }
                Err(e) => out.warning(format!(
                    "warning: could not save state for plugin {}: {}",
                    p.id, e
                )),
            }
        }
    }

    let mut lines: Vec<String> = Vec::new();
    lines.push("# spaph session".to_string());
    lines.push("plugin unload all".to_string());
    lines.push(String::new());

    for (i, p) in plugins.iter().enumerate() {
        let path_str = p.path.display().to_string();
        let load_arg = match &p.class_id {
            Some(c) => format!("{},{}", path_str, c),
            None => path_str,
        };
        let session_alias = p.alias.clone().unwrap_or_else(|| format!("p{}", i + 1));
        lines.push(format!("plugin load \"{}\" as \"{}\"", load_arg, session_alias));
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
        .map_err(|e| SpaphError::Plugin(e.to_string()))?;

    Ok(out)
}

pub(crate) fn zip_directory(dir: &Path, out: &Path) -> Result<()> {
    use std::fs::{self, File};
    use std::io::{Read, Write};

    use zip::CompressionMethod;
    use zip::ZipWriter;
    use zip::write::FileOptions;

    let file = File::create(out).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let mut zw = ZipWriter::new(file);
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    let root_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();

    zw.add_directory(format!("{}/", root_name), options)
        .map_err(|e| SpaphError::Plugin(e.to_string()))?;

    fn add_dir(
        zw: &mut ZipWriter<File>,
        base: &Path,
        prefix: &str,
        options: zip::write::FileOptions<()>,
    ) -> Result<()> {
        for entry in fs::read_dir(base).map_err(|e| SpaphError::Plugin(e.to_string()))? {
            let entry = entry.map_err(|e| SpaphError::Plugin(e.to_string()))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let zip_path = format!("{}{}", prefix, name);
            if path.is_dir() {
                zw.add_directory(format!("{}/", zip_path), options)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
                add_dir(zw, &path, &format!("{}/", zip_path), options)?;
            } else {
                let mut f = File::open(&path).map_err(|e| SpaphError::Plugin(e.to_string()))?;
                let mut buf = Vec::new();
                f.read_to_end(&mut buf)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
                zw.start_file(zip_path, options)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
                zw.write_all(&buf)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
            }
        }
        Ok(())
    }

    add_dir(&mut zw, dir, &format!("{}/", root_name), options)?;

    zw.finish().map_err(|e| SpaphError::Plugin(e.to_string()))?;
    Ok(())
}

/// `session <save|overwrite|load> ...`
pub(crate) fn run_session(parts: &[String]) -> CommandResult {
    if parts.len() < 2 {
        return Err(CommandError::failed(
            "usage: session <save|overwrite|load> ...".to_string(),
        ));
    }
    match parts[1].as_str() {
        "save" => {
            if parts.len() < 3 {
                return Err(CommandError::failed("usage: session save <name>".to_string()));
            }
            validate_session_name(Path::new(&parts[2]))
                .map_err(|e| CommandError::failed(e.to_string()))?;
            let dir_or_zip = resolve_against_working_dir(Path::new(&parts[2]));
            save_session(&dir_or_zip, false)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?
                .finish()
        }
        "overwrite" => {
            if parts.len() < 3 {
                return Err(CommandError::failed(
                    "usage: session overwrite <name>".to_string(),
                ));
            }
            validate_session_name(Path::new(&parts[2]))
                .map_err(|e| CommandError::failed(e.to_string()))?;
            let dir_or_zip = resolve_against_working_dir(Path::new(&parts[2]));
            save_session(&dir_or_zip, true)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?
                .finish()
        }
        "load" => {
            if parts.len() < 3 {
                return Err(CommandError::failed("usage: session load <name>".to_string()));
            }
            validate_session_name(Path::new(&parts[2]))
                .map_err(|e| CommandError::failed(e.to_string()))?;
            let name = PathBuf::from(&parts[2]);
            let script_path = load_session(&name)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            if state::scene().is_active() {
                let canon = std::fs::canonicalize(&script_path).unwrap_or_else(|_| script_path.clone());
                let allowed = state::scene().sessions().iter().any(|s| s == &canon);
                if !allowed {
                    return Err(CommandError::failed(
                        "session is not part of active scene".to_string(),
                    ));
                }
            }
            run_script(&script_path, &spaph_config::ParamValues::new())
                .map_err(|msg| CommandError::failed(format!("session load {}: {}", parts[2], msg)))?;
            Ok(Vec::new().to_output())
        }
        other => Err(CommandError::failed(format!(
            "unknown session action: {}",
            other
        ))),
    }
}

