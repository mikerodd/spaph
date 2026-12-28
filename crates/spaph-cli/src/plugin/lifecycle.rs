//! `plugin load/unload/show/hide/arm/ready/toggle` commands.

use super::*;

/// `plugin load <path>[,<class>] [as <name>] [auto]`
pub(crate) fn run_plugin_load(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin load <path>[,<class>] [as <name>] [auto]".to_string(),
        ));
    }
    let raw = parts[2].as_str();
    let (path_str, class_id) = match raw.split_once(',') {
        Some((p, c)) => (p, Some(c.to_string())),
        None => (raw, None),
    };
    let path = resolve_op_path(Path::new(path_str));
    let mut alias: Option<String> = None;
    let mut auto = false;
    let mut i = 3;
    let mut usage_error = false;
    while i < parts.len() {
        match parts[i].as_str() {
            "as" => {
                if i + 1 < parts.len() {
                    alias = Some(parts[i + 1].clone());
                    i += 2;
                } else {
                    usage_error = true;
                    break;
                }
            }
            "auto" => {
                auto = true;
                i += 1;
            }
            _ => {
                usage_error = true;
                break;
            }
        }
    }
    if usage_error {
        return Err(CommandError::failed(
            "usage: plugin load <path>[,<class>] [as <name>] [auto]".to_string(),
        ));
    }
    let loaded = load_plugin(&path, class_id.as_deref(), alias.as_deref(), auto)?;
    loaded.into_command_result()
}

/// `plugin toggle <plugin_id> [armed|ready]`
pub(crate) fn run_plugin_toggle(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin toggle <plugin_id> [armed|ready]".to_string(),
        ));
    }
    let Some(pid) = resolve_plugin_arg(&parts[2]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    let target = parts.get(3).map(|s| s.as_str()).unwrap_or("ready");
    let action = spaph_app::toggle_plugin(pid, target)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    apply_editor_action(action);
    Ok(vec![format!("plugin {} {}", pid, target)].to_output())
}

/// `plugin ready <plugin_id> [show]`
pub(crate) fn run_plugin_ready(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin ready <plugin_id> [show]".to_string(),
        ));
    }
    let Some(pid) = resolve_plugin_arg(&parts[2]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    let keep_editor = parts.get(3).map(|s| s == "show").unwrap_or(false);
    let action = spaph_app::ready_plugin(pid, keep_editor)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    apply_editor_action(action);
    Ok(vec![format!("plugin {} ready", pid)].to_output())
}

/// `plugin arm <plugin_id> [as <alias>]`
pub(crate) fn run_plugin_arm(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin arm <plugin_id> [as <alias>]".to_string(),
        ));
    }
    let Some(pid) = resolve_plugin_arg(&parts[2]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    let alias = if parts.len() >= 5 && parts[3] == "as" {
        Some(parts[4].as_str())
    } else {
        None
    };
    spaph_app::arm_plugin(pid, alias).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!("plugin {} armed", pid)].to_output())
}

/// `plugin hide <plugin_id>`
pub(crate) fn run_plugin_hide(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin hide <plugin_id>".to_string(),
        ));
    }
    let Some(pid) = resolve_plugin_arg(&parts[2]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    if close_editor_window(pid) {
        return Ok(vec![format!("editor closed for plugin {}", pid)].to_output());
    }
    if spaph_app::has_plugin(pid) {
        return Err(CommandError::failed(format!(
            "plugin {} has no open editor",
            pid
        )));
    }
    Err(CommandError::failed(format!("plugin {} not found", pid)))
}

/// `plugin show <plugin_id>`
pub(crate) fn run_plugin_show(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin show <plugin_id>".to_string(),
        ));
    }
    let Some(pid) = resolve_plugin_arg(&parts[2]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    open_editor_window(pid).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!(
        "editor opened for plugin {} (plugin hide {} closes it)",
        pid, pid
    )]
    .to_output())
}

/// `plugin unload <plugin_id|all>`
pub(crate) fn run_plugin_unload(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin unload <plugin_id|all>".to_string(),
        ));
    }
    if parts[2] == "all" {
        return unload_all_plugins();
    }
    let Some(id) = resolve_plugin_arg(&parts[2]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
    // In scene mode, unload means "take out of service": park the instance
    // in the pool for a later session load, like `unload all` does. The
    // instance is only destroyed outside scene mode (or at scene end).
    if state::scene().is_active() {
        if spaph_app::move_to_pool(id) {
            close_editor_window(id);
            return Ok(vec![format!("moved {} to pool", id)].to_output());
        }
        return Err(CommandError::failed(format!("plugin {} not found", id)));
    }
    unload_plugin(id).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!("unloaded {}", id)].to_output())
}
