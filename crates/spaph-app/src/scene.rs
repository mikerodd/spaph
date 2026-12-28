//! Scene mode: preloading pool instances and resetting task state.

use crate::{
    AppError, AppResult, PluginIdentity, manager, midi_router, unload_plugin, working_dir,
};
use std::path::Path;

pub fn scene_start(manifest: &Path, mut close_editor: impl FnMut(u32)) -> AppResult<()> {
    if crate::scene().is_active() {
        return Err(AppError::conflict(
            "scene already active (use 'scene end' first)",
        ));
    }
    let manifest = if manifest.is_absolute() {
        manifest.to_path_buf()
    } else {
        working_dir()
            .cloned()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
            .join(manifest)
    };
    let text = std::fs::read_to_string(&manifest).map_err(|e| AppError::internal(e.to_string()))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| AppError::invalid(e.to_string()))?;
    let entries_arr = v
        .get("entries")
        .and_then(|x| x.as_array())
        .ok_or_else(|| AppError::invalid("scene manifest missing entries"))?;
    let manifest_dir = manifest.parent().unwrap_or(Path::new("."));
    let mut sessions = Vec::new();
    for item in entries_arr {
        // Entries may be a plain session path or an object; only entries
        // with a session take part in preloading.
        let raw = match item.as_str() {
            Some(s) => Some(s),
            None => match item.as_object() {
                Some(obj) => match obj.get("session") {
                    None => None,
                    Some(v) => Some(
                        v.as_str()
                            .ok_or_else(|| AppError::invalid("invalid session path"))?,
                    ),
                },
                None => return Err(AppError::invalid("invalid scene entry")),
            },
        };
        let Some(s) = raw else { continue };
        let p = manifest_dir.join(s);
        let p = if p.is_dir() {
            p.join("session.spaph")
        } else {
            p
        };
        if !p.exists() {
            return Err(AppError::not_found(format!(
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
        let identities = crate::collect_plugins_from_session(sp)?;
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
    unload_all_instances(&mut close_editor);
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

    *crate::scene().sessions() = sessions;
    *crate::scene().manifest_dir() =
        Some(std::fs::canonicalize(manifest_dir).unwrap_or_else(|_| manifest_dir.to_path_buf()));
    crate::scene().set_active(true);
    crate::performance().set_session(None);
    crate::performance().set_scene(Some(crate::scenes::scene_from_path(&manifest)));
    Ok(())
}

/// Unload every plugin instance, sinks before sources. Used when ending a scene
/// and when starting one (to clear state left by earlier session loads).
fn unload_all_instances(close_editor: &mut impl FnMut(u32)) {
    // A scene transition is a clean slate: stop any playalong left over from
    // the previous session/scene. Its UI card is tied to the scene entry, so
    // after the transition there would be no way to stop it from the UI.
    let _ = crate::backing_unload();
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
                !links
                    .iter()
                    .any(|&(target, source)| source == id && remaining.contains(&target))
            })
            .collect();
        if batch.is_empty() {
            ordered.append(&mut remaining);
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
        // The editor window uses the plugin, so it must close first.
        close_editor(*id);
        let _ = unload_plugin(*id);
    }
    manager().lock().unwrap().reset_next_id();
}

pub fn scene_end(mut close_editor: impl FnMut(u32)) {
    if !crate::scene().is_active() {
        return;
    }
    unload_all_instances(&mut close_editor);
    midi_router().set_global_transpose(0);
    crate::scene().set_active(false);
    crate::scene().clear();
    *crate::scene().manifest_dir() = None;
    crate::performance().clear_scene();
}
