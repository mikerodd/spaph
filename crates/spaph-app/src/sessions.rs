//! The session catalog: sessions discovered directly and through scenes.

use crate::scenes::SceneInfo;
use crate::scripts::{ScriptInfo, display_name};
use crate::{opaque_id, performance, scene, scene_catalog, script_catalog};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A session with the scenes that reference it and whether it can load now.
#[derive(Clone, Debug)]
pub struct SessionEntry {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub exists: bool,
    pub scenes: Vec<String>,
    pub loadable: bool,
    pub reason: Option<String>,
}

fn build(
    scripts: Vec<ScriptInfo>,
    scenes: Vec<SceneInfo>,
    active_sessions: Option<&[PathBuf]>,
) -> Vec<SessionEntry> {
    let mut entries: BTreeMap<String, SessionEntry> = BTreeMap::new();
    for script in scripts.into_iter().filter(|s| s.kind.as_str() == "session") {
        entries.insert(
            script.id.clone(),
            SessionEntry {
                id: script.id,
                name: script.name,
                path: script.path,
                exists: true,
                scenes: Vec::new(),
                loadable: true,
                reason: None,
            },
        );
    }
    for scene in &scenes {
        for session in scene.sessions() {
            let entry = entries
                .entry(session.id.clone())
                .or_insert_with(|| SessionEntry {
                    id: session.id.clone(),
                    name: session.name.clone(),
                    path: session.path.clone(),
                    exists: session.exists,
                    scenes: Vec::new(),
                    loadable: true,
                    reason: None,
                });
            if !scene.name.is_empty() && !entry.scenes.contains(&scene.name) {
                entry.scenes.push(scene.name.clone());
            }
            entry.exists &= session.exists;
        }
    }
    for entry in entries.values_mut() {
        if !entry.exists {
            entry.loadable = false;
            entry.reason = Some("session file not found".to_string());
        } else if let Some(active) = active_sessions
            && !active.contains(&entry.path)
        {
            entry.loadable = false;
            entry.reason = Some("session is not part of the active scene".to_string());
        }
    }
    let mut out: Vec<SessionEntry> = entries.into_values().collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
    out
}

/// Every session from `script_dirs` and scene manifests, with loadability for
/// the current scene.
pub fn session_catalog() -> Vec<SessionEntry> {
    let active = scene().is_active().then(|| scene().sessions().clone());
    build(script_catalog(), scene_catalog(), active.as_deref())
}

/// Record a session that was just loaded, looking it up in the catalog and
/// falling back to its path when it is not discovered.
pub fn mark_session_loaded(path: &Path) {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let entry = session_catalog()
        .into_iter()
        .find(|s| s.path == canonical)
        .unwrap_or_else(|| SessionEntry {
            id: opaque_id(&canonical.to_string_lossy()),
            name: display_name(&canonical),
            path: canonical,
            exists: true,
            scenes: Vec::new(),
            loadable: true,
            reason: None,
        });
    performance().set_session(Some(entry));
}

/// One session by opaque id.
pub fn session_by_id(id: &str) -> Option<SessionEntry> {
    session_catalog().into_iter().find(|s| s.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenes::{SceneEntry, SessionInfo};
    use spaph_config::ScriptKind;

    fn script(id: &str, name: &str, path: &str, kind: ScriptKind) -> ScriptInfo {
        ScriptInfo {
            id: id.into(),
            path: PathBuf::from(path),
            name: name.into(),
            description: None,
            kind,
            params: Vec::new(),
            error: None,
        }
    }

    fn scene_session(id: &str, name: &str, path: &str, exists: bool) -> SessionInfo {
        SessionInfo {
            id: id.into(),
            name: name.into(),
            path: PathBuf::from(path),
            exists,
        }
    }

    fn scene_entry(session: SessionInfo) -> SceneEntry {
        SceneEntry {
            session: Some(session),
            ..Default::default()
        }
    }

    #[test]
    fn catalog_merges_scripts_and_scenes() {
        let scripts = vec![
            script("a", "Solo", "/m/solo.spaph", ScriptKind::Session),
            script("b", "Warmup", "/m/warmup.spaph", ScriptKind::Session),
            script("r", "Home", "/m/home.spaph", ScriptKind::Rig),
        ];
        let scenes = vec![SceneInfo {
            id: "s".into(),
            name: "The Spokes".into(),
            description: None,
            path: PathBuf::from("/m/the-spokes.scene.json"),
            entries: vec![
                scene_entry(scene_session("b", "Warmup", "/m/warmup.spaph", true)),
                scene_entry(scene_session("c", "Set 1", "/m/set1.spaph", true)),
                // Sheet-only entries contribute no session to the catalog.
                SceneEntry {
                    sheet: None,
                    ..Default::default()
                },
            ],
            error: None,
        }];
        let out = build(scripts, scenes, None);
        assert_eq!(out.len(), 3, "rig scripts are not sessions");
        let warmup = out.iter().find(|s| s.id == "b").unwrap();
        assert_eq!(warmup.scenes, vec!["The Spokes"]);
        assert!(warmup.loadable);
        let set1 = out.iter().find(|s| s.id == "c").unwrap();
        assert_eq!(set1.name, "Set 1");
    }

    #[test]
    fn catalog_marks_out_of_scene_and_missing_sessions() {
        let scripts = vec![
            script("a", "Solo", "/m/solo.spaph", ScriptKind::Session),
            script("b", "Warmup", "/m/warmup.spaph", ScriptKind::Session),
        ];
        let scenes = vec![SceneInfo {
            id: "s".into(),
            name: "The Spokes".into(),
            description: None,
            path: PathBuf::from("/m/the-spokes.scene.json"),
            entries: vec![scene_entry(scene_session(
                "b",
                "Warmup",
                "/m/warmup.spaph",
                true,
            ))],
            error: None,
        }];
        let active = vec![PathBuf::from("/m/warmup.spaph")];
        let out = build(scripts, scenes, Some(&active));
        let solo = out.iter().find(|s| s.id == "a").unwrap();
        assert!(!solo.loadable);
        assert!(solo.reason.as_deref().unwrap().contains("active scene"));
        let warmup = out.iter().find(|s| s.id == "b").unwrap();
        assert!(warmup.loadable);

        let scenes = vec![SceneInfo {
            id: "s2".into(),
            name: "Broken".into(),
            description: None,
            path: PathBuf::from("/m/broken.scene.json"),
            entries: vec![scene_entry(scene_session(
                "x",
                "Gone",
                "/m/gone.spaph",
                false,
            ))],
            error: None,
        }];
        let out = build(Vec::new(), scenes, None);
        assert!(!out[0].loadable);
        assert_eq!(out[0].reason.as_deref(), Some("session file not found"));
    }
}
