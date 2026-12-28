//! `plugin connect/disconnect/gain/param` commands.

use super::*;

/// `plugin disconnect <target>`
pub(crate) fn run_plugin_disconnect(parts: &[String]) -> CommandResult {
    if parts.len() != 3 {
        return Err(CommandError::failed(
            "usage: plugin disconnect <target>".to_string(),
        ));
    }
    let Some(dst) = resolve_plugin_arg(&parts[2]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    disconnect_plugin(dst).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!("plugin {} input disconnected", dst)].to_output())
}

/// `plugin connect <source> <target>`
pub(crate) fn run_plugin_connect(parts: &[String]) -> CommandResult {
    if parts.len() != 4 {
        return Err(CommandError::failed(
            "usage: plugin connect <source> <target>".to_string(),
        ));
    }
    let (Some(src), Some(dst)) = (resolve_plugin_arg(&parts[2]), resolve_plugin_arg(&parts[3]))
    else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    connect_plugins(src, dst).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!("plugin {} feeds plugin {}", src, dst)].to_output())
}

/// `plugin gain <plugin_id> <level>`
pub(crate) fn run_plugin_gain(parts: &[String]) -> CommandResult {
    if parts.len() < 4 {
        return Err(CommandError::failed(
            "usage: plugin gain <plugin_id> <level>".to_string(),
        ));
    }
    let (Some(pid), Ok(level)) = (resolve_plugin_arg(&parts[2]), parts[3].parse::<f32>()) else {
        return Err(CommandError::failed(
            "usage: plugin gain <plugin_id> <level>".to_string(),
        ));
    };
    spaph_app::set_plugin_gain(pid, level)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!("volume set to {} for plugin {}", level, pid)].to_output())
}

/// `plugin param <list|get|set> ...`
pub(crate) fn run_plugin_param(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin param <list|get|set> ...".to_string(),
        ));
    }
    match parts[2].as_str() {
        "list" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin param list <plugin_id>".to_string(),
                ));
            }
            let Some(pid) = resolve_plugin_arg(&parts[3]) else {
                return Err(CommandError::failed(
                    "invalid plugin id or alias".to_string(),
                ));
            };
            let params = spaph_app::list_parameters(pid).map_err(CommandError::from)?;
            let out = params
                .iter()
                .map(|p| {
                    format!(
                        "  [{}] {} = {:.4} (range {}..{})",
                        p.index, p.name, p.value, p.min, p.max
                    )
                })
                .collect::<Vec<_>>();
            Ok(out.to_output())
        }
        "get" => {
            if parts.len() < 5 {
                return Err(CommandError::failed(
                    "usage: plugin param get <plugin_id> <index>".to_string(),
                ));
            }
            let (Some(pid), Ok(idx)) = (resolve_plugin_arg(&parts[3]), parts[4].parse::<u32>())
            else {
                return Err(CommandError::failed("invalid ids".to_string()));
            };
            let value = spaph_app::get_parameter(pid, idx).map_err(CommandError::from)?;
            Ok(vec![format!("{}", value)].to_output())
        }
        "set" => {
            if parts.len() < 6 {
                return Err(CommandError::failed(
                    "usage: plugin param set <plugin_id> <index> <value>".to_string(),
                ));
            }
            let (Some(pid), Ok(idx), Ok(value)) = (
                resolve_plugin_arg(&parts[3]),
                parts[4].parse::<u32>(),
                parts[5].parse::<f32>(),
            ) else {
                return Err(CommandError::failed("invalid args".to_string()));
            };
            spaph_app::set_parameter(pid, idx, value as f64).map_err(CommandError::from)?;
            Ok(vec![format!("set param {} = {} for plugin {}", idx, value, pid)].to_output())
        }
        other => Err(CommandError::failed(format!(
            "unknown param action: {}",
            other
        ))),
    }
}
