//! Scene mode: preloading pool instances and resetting task state.

use crate::*;

pub(crate) use spaph_app::{scene_end, scene_start};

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
            scene_start(&manifest, |id| {
                close_editor_window(id);
            })
            .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            Ok(vec!["scene started".to_string()].to_output())
        }
        "end" => {
            scene_end(|id| {
                close_editor_window(id);
            });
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

