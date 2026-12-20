//! Scene manifests (`*.scene.json`) and the sessions they reference.

use crate::{config, opaque_id, scripts::display_name};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// A session referenced by a scene manifest.
#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub exists: bool,
}

/// A scene manifest with its metadata and sessions.
#[derive(Clone, Debug)]
pub struct SceneInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub path: PathBuf,
    pub sessions: Vec<SessionInfo>,
    /// Set when the manifest is invalid; the scene is still listed.
    pub error: Option<String>,
}

fn is_scene_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".scene.json"))
}

fn scene_stem(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| {
            n.strip_suffix(".scene.json")
                .or_else(|| n.strip_suffix(".SCENE.JSON"))
                .unwrap_or(n)
                .to_string()
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "scene".to_string())
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out);
        } else if is_scene_file(&path) {
            out.push(path);
        }
    }
}

fn session_info(manifest_dir: &Path, raw: &str) -> SessionInfo {
    let path = manifest_dir.join(raw);
    let path = if path.is_dir() {
        path.join("session.spaph")
    } else {
        path
    };
    let exists = path.exists();
    let canonical = if exists {
        std::fs::canonicalize(&path).unwrap_or(path.clone())
    } else {
        path.clone()
    };
    let name = std::fs::read_to_string(&canonical)
        .ok()
        .and_then(|text| spaph_config::parse_script_meta(&text).ok())
        .and_then(|meta| meta.name)
        .unwrap_or_else(|| display_name(&canonical));
    SessionInfo {
        id: opaque_id(&canonical.to_string_lossy()),
        name,
        path: canonical,
        exists,
    }
}

pub fn scene_from_path(path: &Path) -> SceneInfo {
    let id = opaque_id(&path.to_string_lossy());
    let fallback = scene_stem(path);
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            return SceneInfo {
                id,
                name: fallback,
                description: None,
                path: path.to_path_buf(),
                sessions: Vec::new(),
                error: Some(e.to_string()),
            };
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(e) => {
            return SceneInfo {
                id,
                name: fallback,
                description: None,
                path: path.to_path_buf(),
                sessions: Vec::new(),
                error: Some(e.to_string()),
            };
        }
    };
    let name = value
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or(&fallback)
        .to_string();
    let description = value
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let manifest_dir = path.parent().unwrap_or(Path::new("."));
    let mut sessions = Vec::new();
    let mut error = None;
    match value.get("sessions").and_then(|v| v.as_array()) {
        Some(list) => {
            for item in list {
                match item.as_str() {
                    Some(raw) => sessions.push(session_info(manifest_dir, raw)),
                    None => error = Some("invalid session path".to_string()),
                }
            }
        }
        None => error = Some("scene manifest missing sessions".to_string()),
    }
    SceneInfo {
        id,
        name,
        description,
        path: path.to_path_buf(),
        sessions,
        error,
    }
}

/// Scan `dirs` recursively for `*.scene.json`, deduplicated by canonical path.
pub fn scan_scenes(dirs: &[PathBuf]) -> Vec<SceneInfo> {
    let mut files = Vec::new();
    for dir in dirs {
        walk(&spaph_config::expand_home(dir), &mut files);
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for path in files {
        let canonical = std::fs::canonicalize(&path).unwrap_or(path);
        if seen.insert(canonical.clone()) {
            out.push(scene_from_path(&canonical));
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// All scenes from the configured `scene_dirs`.
pub fn scene_catalog() -> Vec<SceneInfo> {
    let dirs = config()
        .read()
        .map(|cfg| cfg.scene_dirs.clone())
        .unwrap_or_default();
    scan_scenes(&dirs)
}

/// One scene by opaque id.
pub fn scene_by_id(id: &str) -> Option<SceneInfo> {
    scene_catalog().into_iter().find(|s| s.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "spaph_scenes_{}_{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_reads_names_and_sessions() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        std::fs::write(
            dir.join("sessions").join("warmup.spaph"),
            "# spaph: kind=session\n# spaph: name=Warmup\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("the-spokes.scene.json"),
            r#"{"name":"The Spokes","description":"Rehearsal","sessions":["sessions/warmup.spaph","sessions/missing.spaph"]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("not-a-scene.json"), "{}").unwrap();

        let scenes = scan_scenes(&[dir.clone(), dir.clone()]);
        assert_eq!(scenes.len(), 1, "only *.scene.json, deduplicated");
        let scene = &scenes[0];
        assert_eq!(scene.name, "The Spokes");
        assert_eq!(scene.description.as_deref(), Some("Rehearsal"));
        assert!(scene.error.is_none());
        assert_eq!(scene.sessions.len(), 2);
        assert_eq!(scene.sessions[0].name, "Warmup");
        assert!(scene.sessions[0].exists);
        assert!(!scene.sessions[1].exists);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_manifests_are_listed_with_an_error() {
        let dir = temp_dir("invalid");
        std::fs::write(dir.join("broken.scene.json"), "{not json").unwrap();
        std::fs::write(dir.join("nosessions.scene.json"), "{}").unwrap();
        let scenes = scan_scenes(&[dir.clone()]);
        assert_eq!(scenes.len(), 2);
        assert!(scenes.iter().all(|s| s.error.is_some()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
