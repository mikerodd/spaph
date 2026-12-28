//! Script discovery and metadata, grouped by [`ScriptKind`].

use crate::{config, opaque_id};
use spaph_config::{ParamDecl, ScriptKind, parse_script_meta};
use std::path::{Path, PathBuf};

/// A script found on disk, with its parsed metadata.
#[derive(Clone, Debug)]
pub struct ScriptInfo {
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub description: Option<String>,
    pub kind: ScriptKind,
    pub params: Vec<ParamDecl>,
    /// Set when the metadata could not be parsed; the entry is still listed.
    pub error: Option<String>,
}

/// Best display name for a script path: its stem, or the containing directory
/// for a `session.spaph`.
pub fn display_name(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("script");
    if stem == "session"
        && let Some(dir) = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
    {
        return dir.to_string();
    }
    stem.to_string()
}

/// A script that could not be read or parsed, listed with its error.
fn invalid_script(id: String, name: String, path: &Path, error: String) -> ScriptInfo {
    ScriptInfo {
        id,
        path: path.to_path_buf(),
        name,
        description: None,
        kind: ScriptKind::Other("invalid".into()),
        params: Vec::new(),
        error: Some(error),
    }
}

fn script_from_path(path: &Path) -> ScriptInfo {
    let name = display_name(path);
    let id = opaque_id(&path.to_string_lossy());
    let text = std::fs::read_to_string(path);
    match text {
        Ok(text) => match parse_script_meta(&text) {
            Ok(meta) => ScriptInfo {
                id,
                path: path.to_path_buf(),
                name: meta.name.unwrap_or(name),
                description: meta.description,
                kind: meta.kind.unwrap_or(ScriptKind::Other("generic".into())),
                params: meta.params,
                error: None,
            },
            Err(error) => invalid_script(id, name, path, error),
        },
        Err(error) => invalid_script(id, name, path, error.to_string()),
    }
}

/// Human-readable label for a script kind.
pub fn kind_label(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "rig" => "Rigs",
        "session" => "Sessions",
        "startup" => "Startup",
        "invalid" => "Invalid",
        "generic" => "Scripts",
        _ => "Other",
    }
}

/// Scan `dirs` recursively for `*.spaph`, deduplicated by canonical path.
pub fn scan_scripts(dirs: &[PathBuf]) -> Vec<ScriptInfo> {
    crate::catalog::scan_files(dirs, |p| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("spaph"))
    })
    .iter()
    .map(|p| script_from_path(p))
    .collect()
}

/// Resolve a configured script directory (shared config-path resolution).
fn resolve_script_dir(dir: &Path) -> PathBuf {
    crate::catalog::resolve_working_path(dir)
}

/// Configured `script_dirs`, resolved for direct filesystem access.
pub(crate) fn resolved_script_dirs() -> Vec<PathBuf> {
    config()
        .read()
        .map(|cfg| {
            cfg.script_dirs
                .iter()
                .map(|d| resolve_script_dir(d))
                .collect()
        })
        .unwrap_or_default()
}

/// The first configured script directory, resolved for writes.
pub(crate) fn first_script_dir() -> Option<PathBuf> {
    resolved_script_dirs().into_iter().next()
}

/// All scripts from the configured `script_dirs`.
pub fn script_catalog() -> Vec<ScriptInfo> {
    scan_scripts(&resolved_script_dirs())
}

/// Scripts whose kind matches `kind` (case-insensitive).
pub fn scripts_of_kind(kind: &str) -> Vec<ScriptInfo> {
    script_catalog()
        .into_iter()
        .filter(|s| s.kind.as_str().eq_ignore_ascii_case(kind))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("spaph_scripts_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_reads_kinds_names_and_errors() {
        let dir = temp_dir("scan");
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(
            dir.join("home.spaph"),
            "# spaph: kind=rig\n# spaph: name=Home\n# spaph: description=Studio\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("nested").join("session.spaph"),
            "# spaph: kind=session\n",
        )
        .unwrap();
        std::fs::write(dir.join("bad.spaph"), "# spaph: colour=red\n").unwrap();
        std::fs::write(dir.join("not-a-script.txt"), "ignored").unwrap();

        let found = scan_scripts(&[dir.clone(), dir.clone()]);
        assert_eq!(found.len(), 3, "deduplicated and only .spaph files");
        let rig = found
            .iter()
            .find(|s| s.path.ends_with("home.spaph"))
            .unwrap();
        assert_eq!(rig.kind, ScriptKind::Rig);
        assert_eq!(rig.name, "Home");
        assert_eq!(rig.description.as_deref(), Some("Studio"));
        assert!(rig.error.is_none());
        let session = found
            .iter()
            .find(|s| s.path.ends_with("nested/session.spaph"))
            .unwrap();
        assert_eq!(session.kind, ScriptKind::Session);
        assert_eq!(session.name, "nested", "session.spaph uses its directory");
        let bad = found
            .iter()
            .find(|s| s.path.ends_with("bad.spaph"))
            .unwrap();
        assert!(
            bad.error
                .as_deref()
                .unwrap()
                .contains("unknown script metadata")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
