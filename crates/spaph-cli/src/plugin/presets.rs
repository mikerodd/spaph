//! `plugin preset ...` commands.

use super::*;

/// `plugin preset <list|select|scan|load|save> ...`
pub(crate) fn run_plugin_preset(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin preset <list|select|scan|load|save> ...".to_string(),
        ));
    }
    match parts[2].as_str() {
        "list" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin preset list <plugin_id>".to_string(),
                ));
            }
            let Some(pid) = resolve_plugin_arg(&parts[3]) else {
                return Err(CommandError::failed(
                    "invalid plugin id or alias".to_string(),
                ));
            };
            let presets = spaph_app::list_presets(pid)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            if presets.is_empty() {
                Ok(vec!["(no presets)".to_string()].to_output())
            } else {
                Ok(presets
                    .iter()
                    .enumerate()
                    .map(|(i, name)| format!("  [{}] {}", i + 1, name))
                    .collect::<Vec<_>>()
                    .to_output())
            }
        }
        "select" => {
            // plugin preset select <plugin_id> <preset_id>
            if parts.len() < 5 {
                return Err(CommandError::failed(
                    "usage: plugin preset select <plugin_id> <preset_id>".to_string(),
                ));
            }
            let (Some(pid), Ok(preset)) = (resolve_plugin_arg(&parts[3]), parts[4].parse::<u32>())
            else {
                return Err(CommandError::failed("invalid ids".to_string()));
            };
            if preset == 0 {
                return Err(CommandError::failed("preset id must be >= 1".to_string()));
            }
            let name = spaph_app::select_preset(pid, (preset - 1) as usize)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            Ok(vec![format!(
                "selected preset {} for plugin {}: {}",
                preset, pid, name
            )]
            .to_output())
        }
        "scan" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin preset scan <dir>".to_string(),
                ));
            }
            let dir = resolve_op_path(Path::new(&parts[3]));
            Ok(scan_presets(&dir).to_output())
        }
        "load" => {
            if parts.len() < 5 {
                return Err(CommandError::failed(
                    "usage: plugin preset load <plugin_id> <file>".to_string(),
                ));
            }
            let Some(pid) = resolve_plugin_arg(&parts[3]) else {
                return Err(CommandError::failed(
                    "invalid plugin id or alias".to_string(),
                ));
            };
            let file = resolve_op_path(&PathBuf::from(&parts[4]));
            spaph_app::load_preset(pid, &file).map_err(CommandError::from)?;
            Ok(vec![format!("loaded preset {}", file.display())].to_output())
        }
        "save" => {
            if parts.len() < 5 {
                return Err(CommandError::failed(
                    "usage: plugin preset save <plugin_id> <file>".to_string(),
                ));
            }
            let Some(pid) = resolve_plugin_arg(&parts[3]) else {
                return Err(CommandError::failed(
                    "invalid plugin id or alias".to_string(),
                ));
            };
            let file = resolve_save_path(Path::new(&parts[4]));
            spaph_app::save_preset(pid, &file).map_err(CommandError::from)?;
            Ok(vec![format!("saved preset {}", file.display())].to_output())
        }
        other => Err(CommandError::failed(format!(
            "unknown preset action: {}",
            other
        ))),
    }
}
