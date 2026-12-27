//! Scene manifests (`*.scene.json`) and the sessions they reference.

use crate::{config, opaque_id, scripts::display_name};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// A session referenced by a scene manifest entry.
#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub exists: bool,
}

/// A track-sheet file referenced by a scene entry.
#[derive(Clone, Debug)]
pub struct SheetRef {
    pub id: String,
    pub path: PathBuf,
    pub exists: bool,
}

/// One setlist entry: an optional session to load, an optional sheet
/// to display and/or optional playalong tracks, with optional display
/// metadata. A plain string in the manifest is shorthand for an entry
/// with only `session`.
#[derive(Clone, Debug, Default)]
pub struct SceneEntry {
    pub session: Option<SessionInfo>,
    pub sheet: Option<SheetRef>,
    /// Playalong files (names relative to `backing_dir`), in manifest order.
    /// Several entries are various versions of the same track.
    pub play_along: Vec<String>,
    pub name: Option<String>,
    pub notes: Option<String>,
    pub status: Option<String>,
    /// Set when this entry is malformed; the entry is still listed.
    pub error: Option<String>,
}

impl SceneEntry {
    /// Display name: explicit `name`, then the session's name, then the
    /// sheet's file stem.
    pub fn display_name(&self) -> String {
        if let Some(name) = self.name.as_ref().filter(|n| !n.is_empty()) {
            return name.clone();
        }
        if let Some(session) = &self.session {
            return session.name.clone();
        }
        if let Some(sheet) = &self.sheet {
            return sheet
                .path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        if let Some(first) = self.play_along.first() {
            return Path::new(first)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        String::new()
    }
}

/// A scene manifest with its metadata and setlist entries.
#[derive(Clone, Debug)]
pub struct SceneInfo {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub path: PathBuf,
    pub entries: Vec<SceneEntry>,
    /// Set when the manifest (or an entry in it) is invalid; the scene is
    /// still listed.
    pub error: Option<String>,
}

impl SceneInfo {
    /// Sessions referenced by entries that have one, in entry order.
    pub fn sessions(&self) -> Vec<&SessionInfo> {
        self.entries
            .iter()
            .filter_map(|e| e.session.as_ref())
            .collect()
    }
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

fn sheet_info(manifest_dir: &Path, raw: &str) -> SheetRef {
    let path = manifest_dir.join(raw);
    let exists = path.exists();
    let path = if exists {
        std::fs::canonicalize(&path).unwrap_or(path.clone())
    } else {
        path.clone()
    };
    SheetRef {
        id: opaque_id(&path.to_string_lossy()),
        path,
        exists,
    }
}

fn entry_from_value(manifest_dir: &Path, item: &serde_json::Value) -> SceneEntry {
    if let Some(raw) = item.as_str() {
        return SceneEntry {
            session: Some(session_info(manifest_dir, raw)),
            ..Default::default()
        };
    }
    let Some(obj) = item.as_object() else {
        return SceneEntry {
            error: Some("invalid scene entry".to_string()),
            ..Default::default()
        };
    };
    let mut entry = SceneEntry::default();
    let mut error: Option<String> = None;
    match obj.get("session") {
        None => {}
        Some(v) => match v.as_str() {
            Some(raw) => entry.session = Some(session_info(manifest_dir, raw)),
            None => error = Some("invalid session path".to_string()),
        },
    }
    match obj.get("sheet") {
        None => {}
        Some(v) => match v.as_str() {
            Some(raw) => entry.sheet = Some(sheet_info(manifest_dir, raw)),
            None => {
                error.get_or_insert_with(|| "invalid sheet path".to_string());
            }
        },
    }
    match obj.get("play_along") {
        None => {}
        // A bare string is shorthand for a one-track list.
        Some(v) => match v.as_str() {
            Some(raw) if !raw.trim().is_empty() => {
                entry.play_along.push(raw.to_string());
            }
            Some(_) => {
                error.get_or_insert_with(|| "invalid play_along entry".to_string());
            }
            None => match v.as_array() {
                Some(items) => {
                    for item in items {
                        match item.as_str() {
                            Some(raw) if !raw.trim().is_empty() => {
                                entry.play_along.push(raw.to_string())
                            }
                            _ => {
                                error.get_or_insert_with(|| "invalid play_along entry".to_string());
                            }
                        }
                    }
                }
                None => {
                    error.get_or_insert_with(|| "invalid play_along".to_string());
                }
            },
        },
    }
    entry.name = obj.get("name").and_then(|v| v.as_str()).map(str::to_string);
    entry.notes = obj
        .get("notes")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    entry.status = obj
        .get("status")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    if entry.session.is_none() && entry.sheet.is_none() && entry.play_along.is_empty() {
        error.get_or_insert_with(|| "entry has neither session, sheet, nor play_along".to_string());
    }
    entry.error = error;
    entry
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
                entries: Vec::new(),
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
                entries: Vec::new(),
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
    let mut entries = Vec::new();
    let mut error = None;
    match value.get("entries").and_then(|v| v.as_array()) {
        Some(list) => {
            for item in list {
                let entry = entry_from_value(manifest_dir, item);
                if error.is_none() {
                    error = entry.error.clone();
                }
                entries.push(entry);
            }
        }
        None => error = Some("scene manifest missing entries".to_string()),
    }
    SceneInfo {
        id,
        name,
        description,
        path: path.to_path_buf(),
        entries,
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
    let dirs: Vec<PathBuf> = config()
        .read()
        .map(|cfg| {
            cfg.scene_dirs
                .iter()
                .map(|d| crate::catalog::resolve_scan_dir(d))
                .collect::<Vec<PathBuf>>()
        })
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
        let dir =
            std::env::temp_dir().join(format!("spaph_scenes_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_reads_names_and_entries() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        std::fs::create_dir_all(dir.join("tracks")).unwrap();
        std::fs::write(
            dir.join("sessions").join("warmup.spaph"),
            "# spaph: kind=session\n# spaph: name=Warmup\n",
        )
        .unwrap();
        std::fs::write(dir.join("tracks").join("warmup.json"), "{}").unwrap();
        std::fs::write(
            dir.join("the-spokes.scene.json"),
            r#"{"name":"The Spokes","description":"Rehearsal","entries":[
                "sessions/warmup.spaph",
                {"session":"sessions/missing.spaph","sheet":"tracks/warmup.json",
                 "name":"Warmup (take 2)","notes":"Artist | 120 BPM","status":"Rehearsed"},
                {"sheet":"tracks/gone.json"}
            ]}"#,
        )
        .unwrap();
        std::fs::write(dir.join("not-a-scene.json"), "{}").unwrap();

        let scenes = scan_scenes(&[dir.clone(), dir.clone()]);
        assert_eq!(scenes.len(), 1, "only *.scene.json, deduplicated");
        let scene = &scenes[0];
        assert_eq!(scene.name, "The Spokes");
        assert_eq!(scene.description.as_deref(), Some("Rehearsal"));
        assert!(scene.error.is_none());
        assert_eq!(scene.entries.len(), 3);
        // String shorthand: session only.
        let first = &scene.entries[0];
        assert_eq!(first.session.as_ref().unwrap().name, "Warmup");
        assert!(first.session.as_ref().unwrap().exists);
        assert!(first.sheet.is_none());
        assert_eq!(first.display_name(), "Warmup");
        // Full object entry.
        let second = &scene.entries[1];
        let session = second.session.as_ref().unwrap();
        assert!(!session.exists);
        assert!(second.sheet.as_ref().unwrap().exists);
        assert_eq!(second.notes.as_deref(), Some("Artist | 120 BPM"));
        assert_eq!(second.status.as_deref(), Some("Rehearsed"));
        assert_eq!(second.display_name(), "Warmup (take 2)");
        // Sheet-only entry with a missing file.
        let third = &scene.entries[2];
        assert!(third.session.is_none());
        assert!(!third.sheet.as_ref().unwrap().exists);
        assert_eq!(third.display_name(), "gone");
        // Derived session list skips the sheet-only entry.
        let sessions = scene.sessions();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].name, "Warmup");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn play_along_entries_keep_manifest_order() {
        let dir = temp_dir("playalong");
        std::fs::write(
            dir.join("band.scene.json"),
            r#"{"name":"Band","entries":[
                {"session":"sessions/x.spaph",
                 "play_along":["Song - Original.flac","Song - Rehearsal.flac"]},
                {"play_along":["Backing Only.flac"]},
                {"session":"sessions/x.spaph","play_along":"Song.flac"},
                {"session":"sessions/x.spaph","play_along":["Ok.flac",42]}
            ]}"#,
        )
        .unwrap();
        let scenes = scan_scenes(std::slice::from_ref(&dir));
        let scene = &scenes[0];
        assert_eq!(scene.entries.len(), 4);
        assert_eq!(
            scene.entries[0].play_along,
            ["Song - Original.flac", "Song - Rehearsal.flac"]
        );
        assert!(scene.entries[0].error.is_none());
        // A playalong-only entry is valid on its own.
        assert_eq!(scene.entries[1].play_along, ["Backing Only.flac"]);
        assert!(scene.entries[1].error.is_none());
        assert_eq!(scene.entries[1].display_name(), "Backing Only");
        // A bare string is a one-track list.
        assert_eq!(scene.entries[2].play_along, ["Song.flac"]);
        assert!(scene.entries[2].error.is_none());
        // Bad items are reported but good ones are kept.
        assert_eq!(scene.entries[3].play_along, ["Ok.flac"]);
        assert!(scene.entries[3].error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_entries_are_listed_with_errors() {
        let dir = temp_dir("entries");
        std::fs::write(
            dir.join("bad.scene.json"),
            r#"{"name":"Bad","entries":[{"notes":"no session or sheet"},42]}"#,
        )
        .unwrap();
        let scenes = scan_scenes(std::slice::from_ref(&dir));
        assert_eq!(scenes.len(), 1);
        let scene = &scenes[0];
        assert_eq!(scene.entries.len(), 2, "entries are never dropped");
        assert!(scene.entries.iter().all(|e| e.error.is_some()));
        assert!(scene.error.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_manifests_are_listed_with_an_error() {
        let dir = temp_dir("invalid");
        std::fs::write(dir.join("broken.scene.json"), "{not json").unwrap();
        std::fs::write(dir.join("nosessions.scene.json"), "{}").unwrap();
        let scenes = scan_scenes(std::slice::from_ref(&dir));
        assert_eq!(scenes.len(), 2);
        assert!(scenes.iter().all(|s| s.error.is_some()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
