//! Session and scene file persistence.

use crate::*;

pub(crate) use spaph_app::{SessionSaveReport, load_session, save_session, validate_session_name};

/// Load a catalog entry, refusing entries that are not loadable now, and
/// record it as the active session.
#[cfg(feature = "web")]
pub(crate) fn load_session_entry(
    entry: &spaph_app::SessionEntry,
) -> std::result::Result<(), String> {
    if !entry.loadable {
        return Err(entry
            .reason
            .clone()
            .unwrap_or_else(|| "session is not loadable".to_string()));
    }
    let script = spaph_app::load_session(&entry.path).map_err(|e| e.to_string())?;
    run_script(&script, &spaph_config::ParamValues::new())
        .map_err(|msg| format!("session load {}: {}", entry.name, msg))?;
    spaph_app::apply_session_presets(&script);
    spaph_app::normalize_plugin_aliases();
    spaph_app::mark_session_loaded(&script);
    Ok(())
}

/// Format a completed save: the saved line on stdout, warnings on stderr.
fn session_saved(report: SessionSaveReport) -> CommandResult {
    let lines = vec![format!(
        "session saved: {}{}",
        report.saved.display(),
        if report.zip { " (zip)" } else { "" }
    )];
    if report.warnings.is_empty() {
        Ok(lines.to_output())
    } else {
        Err(CommandError::warning(report.warnings.join("\n")).with_output(lines))
    }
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
                return Err(CommandError::failed(
                    "usage: session save <name>".to_string(),
                ));
            }
            validate_session_name(Path::new(&parts[2]))
                .map_err(|e| CommandError::failed(e.to_string()))?;
            session_saved(
                save_session(Path::new(&parts[2]), false)
                    .map_err(|e| CommandError::failed(format!("error: {}", e)))?,
            )
        }
        "overwrite" => {
            if parts.len() < 3 {
                return Err(CommandError::failed(
                    "usage: session overwrite <name>".to_string(),
                ));
            }
            validate_session_name(Path::new(&parts[2]))
                .map_err(|e| CommandError::failed(e.to_string()))?;
            session_saved(
                save_session(Path::new(&parts[2]), true)
                    .map_err(|e| CommandError::failed(format!("error: {}", e)))?,
            )
        }
        "load" => {
            if parts.len() < 3 {
                return Err(CommandError::failed(
                    "usage: session load <name>".to_string(),
                ));
            }
            validate_session_name(Path::new(&parts[2]))
                .map_err(|e| CommandError::failed(e.to_string()))?;
            let name = PathBuf::from(&parts[2]);
            let script_path =
                load_session(&name).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            if state::scene().is_active() {
                let canon =
                    std::fs::canonicalize(&script_path).unwrap_or_else(|_| script_path.clone());
                let allowed = state::scene().sessions().iter().any(|s| s == &canon);
                if !allowed {
                    return Err(CommandError::failed(
                        "session is not part of active scene".to_string(),
                    ));
                }
            }
            run_script(&script_path, &spaph_config::ParamValues::new()).map_err(|msg| {
                CommandError::failed(format!("session load {}: {}", parts[2], msg))
            })?;
            spaph_app::apply_session_presets(&script_path);
            spaph_app::normalize_plugin_aliases();
            spaph_app::mark_session_loaded(&script_path);
            Ok(Vec::new().to_output())
        }
        other => Err(CommandError::failed(format!(
            "unknown session action: {}",
            other
        ))),
    }
}
