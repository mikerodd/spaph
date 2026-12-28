//! Resolving and preparing a session for loading.

use super::*;

/// Validate a session name (final path component) for portability/safety.
pub fn validate_session_name(name: &Path) -> AppResult<()> {
    let final_name = name.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if final_name.is_empty() {
        return Err(AppError::invalid("session name must not be empty"));
    }
    if final_name == "." || final_name == ".." {
        return Err(AppError::invalid("invalid session name"));
    }
    for c in final_name.chars() {
        if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            return Err(AppError::invalid(format!(
                "invalid character in session name: {:?}",
                c
            )));
        }
    }
    Ok(())
}

/// Resolve a user-supplied save target (directory or zip). Absolute paths are
/// used unchanged; relative names go into the first configured `script_dirs`
/// entry, anchored to the startup working directory, so saved sessions are
/// discovered by the session catalog.
pub fn resolve_session_save_path(name: &Path) -> AppResult<PathBuf> {
    if name.is_absolute() {
        return Ok(name.to_path_buf());
    }
    let dir = crate::scripts::first_script_dir()
        .ok_or_else(|| AppError::invalid("no script directory configured"))?;
    Ok(dir.join(name))
}

/// Resolve a user-supplied load target. Keep working-directory paths working
/// (including legacy sessions saved there), then fall back to `script_dirs`.
fn resolve_session_load_path(name: &Path) -> PathBuf {
    if name.is_absolute() {
        return name.to_path_buf();
    }
    let base = working_dir()
        .cloned()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let direct = base.join(name);
    if direct.exists() {
        return direct;
    }
    for dir in crate::scripts::resolved_script_dirs() {
        let candidate = dir.join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    direct
}

/// Fresh per-process temp directory for (un)zipping a session.
pub(super) fn fresh_session_temp_dir() -> AppResult<PathBuf> {
    let tmp = std::env::temp_dir().join(format!("spaph_session_{}", std::process::id()));
    if tmp.exists() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    std::fs::create_dir_all(&tmp).map_err(|e| AppError::internal(e.to_string()))?;
    Ok(tmp)
}

/// Resolve a session name to a runnable script path, extracting zips to a temp dir.
pub fn load_session(name: &Path) -> AppResult<PathBuf> {
    validate_session_name(name)?;
    let resolved = resolve_session_load_path(name);
    if resolved.is_dir() {
        let sp = resolved.join("session.spaph");
        if !sp.exists() {
            return Err(AppError::invalid(format!(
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
        let file = std::fs::File::open(&resolved).map_err(|e| AppError::internal(e.to_string()))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| AppError::internal(e.to_string()))?;
        let tmp = fresh_session_temp_dir()?;
        archive
            .extract(&tmp)
            .map_err(|e| AppError::internal(e.to_string()))?;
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
        return Err(AppError::invalid("no session.spaph in zip"));
    }
    if resolved.is_file() {
        return Ok(resolved);
    }
    Err(AppError::not_found(format!(
        "session not found: {}",
        resolved.display()
    )))
}
