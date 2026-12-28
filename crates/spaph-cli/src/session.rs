//! Session and scene file persistence.

use crate::*;

pub(crate) use spaph_app::{SessionSaveReport, save_session, validate_session_name};

/// Load a catalog entry, refusing entries that are not loadable now, and
/// record it as the active session.
#[cfg(feature = "web")]
pub(crate) fn load_session_entry(entry: &spaph_app::SessionEntry) -> spaph_app::AppResult<()> {
    let script = spaph_app::prepare_session_entry(entry)?;
    run_session_script(&script, &entry.name)
}

/// Run a resolved session script and finish its bookkeeping in one place.
fn run_session_script(script: &std::path::Path, label: &str) -> spaph_app::AppResult<()> {
    run_script(script, &spaph_config::ParamValues::new())
        .map_err(|msg| spaph_app::AppError::invalid(format!("session load {}: {}", label, msg)))?;
    spaph_app::complete_session_load(script);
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
            let name = Path::new(&parts[2]);
            validate_session_name(name).map_err(|e| CommandError::failed(e.to_string()))?;
            // Inside a script, an existing script-relative candidate wins;
            // otherwise keep the name for the app-layer resolution
            // (working dir, then script_dirs catalog lookup).
            let script_candidate = current_script_dir()
                .map(|sd| sd.join(name))
                .filter(|c| c.exists());
            let script_path =
                spaph_app::prepare_session_load(script_candidate.as_deref().unwrap_or(name))
                    .map_err(CommandError::from)?;
            run_session_script(&script_path, &parts[2]).map_err(CommandError::from)?;
            Ok(Vec::new().to_output())
        }
        other => Err(CommandError::failed(format!(
            "unknown session action: {}",
            other
        ))),
    }
}
