//! Scene mode: preloading pool instances and resetting task state.

use crate::*;

pub(crate) fn scene_start(manifest: &Path) -> Result<()> {
    if state::scene().is_active() {
        return Err(SpaphError::Plugin(
            "scene already active (use 'scene end' first)".into(),
        ));
    }
    let manifest = if manifest.is_absolute() {
        manifest.to_path_buf()
    } else {
        state::app()
            .working_dir()
            .cloned()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
            .join(manifest)
    };
    let text = std::fs::read_to_string(&manifest).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let sessions_arr = v
        .get("sessions")
        .and_then(|x| x.as_array())
        .ok_or_else(|| SpaphError::Plugin("scene manifest missing sessions".into()))?;
    let manifest_dir = manifest.parent().unwrap_or(Path::new("."));
    let mut sessions = Vec::new();
    for s in sessions_arr {
        let s = s
            .as_str()
            .ok_or_else(|| SpaphError::Plugin("invalid session path".into()))?;
        let p = manifest_dir.join(s);
        let p = if p.is_dir() {
            p.join("session.spaph")
        } else {
            p
        };
        if !p.exists() {
            return Err(SpaphError::Plugin(format!(
                "session not found: {}",
                p.display()
            )));
        }
        // Canonicalize so later comparisons (scene load) are path-stable regardless of
        // how the user spells the relative path.
        sessions.push(std::fs::canonicalize(&p).unwrap_or(p));
    }

    // Count max instances needed per identity across all sessions.
    let mut counts: std::collections::HashMap<PluginIdentity, usize> =
        std::collections::HashMap::new();
    for sp in &sessions {
        let identities = collect_plugins_from_session(sp)?;
        let mut per: std::collections::HashMap<PluginIdentity, usize> =
            std::collections::HashMap::new();
        for id in identities {
            *per.entry(id).or_default() += 1;
        }
        for (id, n) in per {
            let e = counts.entry(id).or_default();
            *e = (*e).max(n);
        }
    }

    // A scene starts from a clean slate: drop plugins left over from earlier
    // `session load` commands (and any previous scene state), and reset the
    // global transpose so it cannot leak into the scene's sessions.
    unload_all_instances();
    midi_router().set_global_transpose(0);

    // Load pool instances.
    {
        let mut mgr = manager().lock().unwrap();
        for (identity, count) in &counts {
            for _ in 0..*count {
                let id = mgr.load_as_with_class(
                    &identity.path,
                    None,
                    identity.class_id.as_deref(),
                    false,
                )?;
                mgr.push_pool(id);
            }
        }
    }

    *state::scene().sessions() = sessions;
    *state::scene().manifest_dir() = Some(std::fs::canonicalize(manifest_dir).unwrap_or_else(|_| manifest_dir.to_path_buf()));
    state::scene().set_active(true);
    Ok(())
}

/// Unload every plugin instance, sinks before sources. Used when ending a scene
/// and when starting one (to clear state left by earlier session loads).
pub(crate) fn unload_all_instances() {
    let mgr = manager().lock().unwrap();
    let links = mgr.links(); // (target, source): source feeds target
    let ids: Vec<u32> = mgr.list().iter().map(|p| p.id).collect();
    drop(mgr);

    // Unload sinks (targets) before sources so that a plugin's dependencies
    // are still alive when it is dropped. This prevents dangling references
    // in plugins like amsynth that access freed memory during effClose.
    let mut ordered = Vec::with_capacity(ids.len());
    let mut remaining = ids;
    while !remaining.is_empty() {
        let batch: Vec<u32> = remaining
            .iter()
            .copied()
            .filter(|&id| {
                !links.iter().any(|&(target, source)| source == id && remaining.contains(&target))
            })
            .collect();
        if batch.is_empty() {
            ordered.extend(remaining.drain(..));
            break;
        }
        for id in &batch {
            remaining.retain(|&x| x != *id);
        }
        ordered.extend(batch);
    }

    // Per-plugin unload (same path as `plugin unload all`), in reverse dependency
    // order so that sinks are dropped before their sources.
    for id in &ordered {
        let _ = unload_plugin(*id);
    }
    manager().lock().unwrap().reset_next_id();
}

pub(crate) fn scene_end() {
    if !state::scene().is_active() {
        return;
    }
    unload_all_instances();
    midi_router().set_global_transpose(0);
    state::scene().set_active(false);
    state::scene().clear();
    *state::scene().manifest_dir() = None;
}

/// `scene <start|end|list> ...`
pub(crate) fn run_scene(parts: &[String]) -> CommandResult {
    if parts.len() < 2 {
        return Err(CommandError::failed(
            "usage: scene <start|end|list> ...".to_string(),
        ));
    }
    match parts[1].as_str() {
        "start" => {
            if parts.len() < 3 {
                return Err(CommandError::failed(
                    "usage: scene start <manifest>".to_string(),
                ));
            }
            let manifest = resolve_against_working_dir(Path::new(&parts[2]));
            scene_start(&manifest).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            Ok(vec!["scene started".to_string()].to_output())
        }
        "end" => {
            scene_end();
            Ok(vec!["scene ended".to_string()].to_output())
        }
        "list" => {
            let sessions = state::scene().sessions();
            if sessions.is_empty() {
                Ok(vec!["(no active scene)".to_string()].to_output())
            } else {
                Ok(sessions
                    .iter()
                    .map(|s| format!("  {}", s.display()))
                    .collect::<Vec<_>>()
                    .to_output())
            }
        }
        other => Err(CommandError::failed(format!(
            "unknown scene action: {}",
            other
        ))),
    }
}

