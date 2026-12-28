//! Working-directory path resolution shared by all config-declared paths.

use crate::Config;
use std::path::{Path, PathBuf};

/// Expand a leading `~` component to the current user's home directory.
///
/// `~user/...` is left unchanged, and the original path is returned if the home
/// directory cannot be determined.
pub fn expand_home(path: &Path) -> PathBuf {
    expand_home_with(path, home_dir())
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    home.map(PathBuf::from)
}

pub(crate) fn expand_home_with(path: &Path, home: Option<PathBuf>) -> PathBuf {
    let Ok(rest) = path.strip_prefix("~") else {
        return path.to_path_buf();
    };
    let Some(home) = home else {
        return path.to_path_buf();
    };
    if rest.as_os_str().is_empty() {
        home
    } else {
        home.join(rest)
    }
}

/// Resolve a config-declared path (script/scene/preset/plugin dirs, the
/// startup script, the backing folder): `~` is expanded, absolute paths pass
/// through, and relative paths anchor to the startup working directory —
/// the one anchor for the whole system (operations inside a script are the
/// single exception, handled by the CLI's per-operation resolution).
pub fn resolve_working_path(path: &Path, working: Option<&Path>) -> PathBuf {
    let dir = expand_home(path);
    if dir.is_absolute() {
        return dir;
    }
    match working {
        Some(base) => base.join(dir),
        None => dir,
    }
}

/// Resolve the backing-track folder against the working directory (see
/// [`resolve_working_path`]).
pub fn resolve_backing_dir(cfg: &Config, working: Option<&Path>) -> Option<PathBuf> {
    cfg.backing_dir
        .as_ref()
        .map(|dir| resolve_working_path(dir, working))
}

/// Resolve the startup script path against the working directory (see
/// [`resolve_working_path`]).
pub fn resolve_script(cfg: &Config, working: Option<&Path>) -> Option<PathBuf> {
    cfg.script
        .as_ref()
        .map(|script| resolve_working_path(script, working))
}
