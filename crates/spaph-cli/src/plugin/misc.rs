//! `plugin preset/fav/scan/available/classes/list` commands.

use super::*;

/// `plugin fav <add|remove|list> ...`
pub(crate) fn run_plugin_fav(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin fav <add|remove|list> ...".to_string(),
        ));
    }
    match parts[2].as_str() {
        "add" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin fav add <name-or-path>".to_string(),
                ));
            }
            fav_add(&parts[3])
                .map_err(|e| CommandError::failed(format!("error: {}", e)))
                .to_output()
        }
        "remove" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin fav remove <name-or-path>".to_string(),
                ));
            }
            fav_remove(&parts[3])
                .map_err(|e| CommandError::failed(format!("error: {}", e)))
                .to_output()
        }
        "list" => fav_list()
            .map_err(|e| CommandError::failed(format!("error: {}", e)))
            .to_output(),
        _ => Err(CommandError::failed(
            "usage: plugin fav <add|remove|list>".to_string(),
        )),
    }
}

/// `plugin scan`
pub(crate) fn run_plugin_scan(_parts: &[String]) -> CommandResult {
    let report = scan_plugins().map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    let mut out = OutputBuffer::default();
    if let Some(warning) = report.warning {
        out.warning(warning);
    }
    for line in report.lines {
        out.line(line);
    }
    out.finish()
}

/// `plugin available [pattern]`
pub(crate) fn run_plugin_available(parts: &[String]) -> CommandResult {
    let pattern = parts.get(2).map(|s| s.as_str());
    list_available(pattern)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))
        .to_output()
}

/// `plugin classes <path>`
pub(crate) fn run_plugin_classes(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin classes <path>".to_string(),
        ));
    }
    let path = resolve_op_path(Path::new(&parts[2]));
    let classes = spaph_vst3::list_classes(&path)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    let mut out = vec![format!("{} classes:", classes.len())];
    for (name, cid) in classes {
        out.push(format!("  {}  ({})", name, cid));
    }
    Ok(out.to_output())
}

/// `plugin list [fav|avail|pool|all|armed]`
pub(crate) fn run_plugin_list(parts: &[String]) -> CommandResult {
    let sub = parts.get(2).map(|s| s.as_str());
    let pattern = parts.get(3).map(|s| s.as_str());
    if sub == Some("fav") {
        return fav_list()
            .map_err(|e| CommandError::failed(format!("error: {}", e)))
            .to_output();
    }
    if sub == Some("avail") {
        return list_available(pattern)
            .map_err(|e| CommandError::failed(format!("error: {}", e)))
            .to_output();
    }
    if sub == Some("pool") {
        let list = spaph_app::pool_plugin_views();
        if list.is_empty() {
            return Ok(vec!["(no pooled plugins)".to_string()].to_output());
        }
        return Ok(list
            .iter()
            .map(|p| format!("  #{} {}", p.id, p.name))
            .collect::<Vec<_>>()
            .to_output());
    }
    if sub == Some("all") {
        let list = spaph_app::all_plugin_views();
        if list.is_empty() {
            return Ok(vec!["(no plugins loaded)".to_string()].to_output());
        }
        return Ok(list
            .iter()
            .map(|p| {
                format!(
                    "  #{} {}{}",
                    p.id,
                    p.name,
                    if p.armed { " (armed)" } else { " (pool)" }
                )
            })
            .collect::<Vec<_>>()
            .to_output());
    }
    if sub.is_none() || sub == Some("armed") {
        let list = spaph_app::armed_plugin_views();
        if list.is_empty() {
            return Ok(vec!["(no armed plugins)".to_string()].to_output());
        }
        let mut out = Vec::new();
        for p in list {
            let midi_str = if p.midi_connections.is_empty() {
                "none".to_string()
            } else {
                p.midi_connections
                    .iter()
                    .map(|c| {
                        let mut s = c.port.clone();
                        if let Some(ch) = c.channel {
                            s.push_str(&format!(" (ch{})", ch));
                        } else {
                            s.push_str(" (all)");
                        }
                        if let Some((lo, hi)) = c.note_range {
                            s.push_str(&format!(
                                " notes {}-{}",
                                spaph_midi_router::note_name(lo),
                                spaph_midi_router::note_name(hi)
                            ));
                        }
                        match c.event_filter.as_str() {
                            "NotesOnly" => s.push_str(" NOCC"),
                            "CcOnly" => s.push_str(" CC"),
                            _ => {}
                        }
                        s
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let audio_str = p.audio_output.clone().unwrap_or_else(|| "no".to_string());
            let alias_str = p
                .alias
                .as_ref()
                .map(|a| format!(" as {}", a))
                .unwrap_or_default();
            let input_str = p
                .input_from
                .map(|s| format!(" | input: #{}", s))
                .unwrap_or_default();
            out.push(format!(
                "  #{}{} {} ({}) - {} params{} | midi: {} | audio: {}",
                p.id, alias_str, p.name, p.format, p.num_params, input_str, midi_str, audio_str
            ));
        }
        return Ok(out.to_output());
    }
    Ok(Vec::new().to_output())
}
