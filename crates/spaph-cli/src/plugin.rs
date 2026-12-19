//! Plugin instance commands and their lifecycle helpers.

use crate::*;

/// Resolve a plugin argument (numeric id or alias) to an id. Takes the manager lock, so it must
/// not be called while the lock is already held.
pub(crate) fn resolve_plugin_arg(token: &str) -> Option<u32> {
    manager().lock().unwrap().resolve(token)
}

pub(crate) fn load_plugin(
    path: &PathBuf,
    class_id: Option<&str>,
    alias: Option<&str>,
    auto: bool,
) -> Result<LoadedPlugin> {
    let mut out = OutputBuffer::default();
    if state::scene().is_active() {
        let path = path.clone();
        let identity = PluginIdentity {
            path: path.clone(),
            class_id: class_id.map(|s| s.to_string()),
        };
        let mut mgr = manager().lock().unwrap();
        let id = mgr
            .pop_pool(&identity)
            .ok_or_else(|| {
                SpaphError::Plugin(format!("no pooled plugin for {}", path.display()))
            })?;
        mgr.arm(id, alias)?;
        let instance = mgr.get_instance(id);
        drop(mgr);
        if let Some(inst) = instance {
            let _ = inst.lock().unwrap().activate();
        }
        out.line(format!(
            "armed plugin #{}{}",
            id,
            alias.map(|a| format!(" as {}", a)).unwrap_or_default()
        ));
        return Ok(LoadedPlugin { id, output: out });
    }

    // Allow loading by name from the scanned index.
    let (path, class_id) = if !path.exists() && path.components().count() == 1 {
        let text = std::fs::read_to_string(plugin_index_path()).unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let mut found: Option<(PathBuf, Option<String>)> = None;
        if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
            for e in entries {
                let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("");
                if name.eq_ignore_ascii_case(&path.to_string_lossy()) {
                    let p = PathBuf::from(e.get("path").and_then(|x| x.as_str()).unwrap_or(""));
                    let cid = e
                        .get("class_id")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string());
                    found = Some((p, cid));
                    break;
                }
            }
        }
        match found {
            Some((p, c)) => (p, c.or(class_id.map(|s| s.to_string()))),
            None => (path.clone(), class_id.map(|s| s.to_string())),
        }
    } else {
        (path.clone(), class_id.map(|s| s.to_string()))
    };
    tracing::info!("load: calling plugin loader for {}", path.display());
    let id = manager()
        .lock()
        .unwrap()
        .load_as_with_class(&path, alias, class_id.as_deref(), true)?;
    tracing::info!("load: plugin registered as #{}", id);
    let mgr = manager().lock().unwrap();
    let summary = mgr.list().into_iter().find(|s| s.id == id).unwrap();
    drop(mgr);
    out.line(format!("Loaded plugin #{}: {}", id, summary.name));
    out.line(format!("Vendor:  {}", summary.vendor));
    out.line(format!("Format:  {:?}", summary.format));
    out.line(format!("Inputs:  {}", summary.num_inputs));
    out.line(format!("Outputs: {}", summary.num_outputs));
    out.line(format!("Params:  {}", summary.num_params));
    // Activate the plugin before opening its editor: some plugins (e.g. sforzando) only paint
    // their UI correctly once processing has been started.
    if let Some(inst) = manager().lock().unwrap().get_instance(id) {
        let _ = inst.lock().unwrap().activate();
    }
    // Show the plugin editor by default, like `plugin show`. Failure (no GUI, or no display)
    // must not fail the load itself.
    match open_editor_window(id) {
        Ok(()) => {
            // Service the new window once immediately so it is painted without waiting for the
            // next console-loop tick.
            pump_editors();
            out.line(format!(
                "editor opened for plugin {} (plugin hide {} closes it)",
                id, id
            ));
        }
        Err(e) => out.warning(format!(
            "warning: could not open editor for plugin {}: {}",
            id, e
        )),
    }
    // Auto-connect defaults only when explicitly requested (`auto`), so scripts and
    // interactive loads are consistent: connections are opt-in.
    if auto {
        if let Ok(cfg) = config().read() {
            if let Some(port) = &cfg.defaults.midi_input {
                match midi_connect(
                    port.clone(),
                    id,
                    None,
                    None,
                    MidiEventFilter::All,
                    None,
                ) {
                    Ok(lines) => {
                        for line in lines.into_lines() {
                            out.line(line);
                        }
                    }
                    Err(CommandError {
                        output,
                        message,
                        warning,
                    }) => {
                        for line in output {
                            out.line(line);
                        }
                        if warning {
                            out.warning(message);
                        } else {
                            out.error(message);
                        }
                    }
                }
                out.line(format!("  midi: connected to {}", port));
            }
            if let Some(dev) = &cfg.defaults.audio_output {
                let devs = spaph_audio::list_devices().unwrap_or_default();
                let idx = devs.iter().position(|d| d == dev);
                let mgr = manager().lock().unwrap();
                let inst = mgr.get_instance(id);
                let q = mgr.get_midi_queue(id);
                let gain = mgr.get_gain_handle(id);
                drop(mgr);
                if let (Some(inst), Some(q), Some(gain)) = (inst, q, gain) {
                    let _ = spaph_audio::set_output_device(idx);
                    if let Ok(_) = spaph_audio::arm(id, inst, gain, q) {
                        let name = spaph_audio::device_name(idx).unwrap_or_else(|| dev.clone());
                        // Armed state is tracked by spaph_audio (active_ids); no manager update needed.
                        out.line(format!("  audio: connected to {}", name));
                    } else {
                        out.warning(format!(
                            "warning: failed to arm audio for default device {}",
                            dev
                        ));
                    }
                }
            }
        }
    }
    Ok(LoadedPlugin { id, output: out })
}

/// Unload one plugin: close its editor, disconnect its audio and MIDI, then drop it.
/// The manager lock must not be held by the caller, since the MIDI teardown takes it.
pub(crate) fn unload_plugin(id: u32) -> std::result::Result<(), String> {
    // The editor window uses the plugin, so close it first.
    close_editor_window(id);
    // MIDI threads keep feeding the plugin's queue until stopped; "no matching connection"
    // just means this plugin had no MIDI input.
    disconnect_plugin_routes(id);
    {
        let mut mgr = manager().lock().unwrap();
        // Unloading also removes links where this plugin was a source.
        mgr.unload(id).map_err(|e| e.to_string())?;
    }
    spaph_audio::detach(id);
    Ok(())
}

/// `plugin unload all`: unload every plugin, reporting each failure.
pub(crate) fn unload_all_plugins() -> CommandResult {
    let mut out = OutputBuffer::default();
    if state::scene().is_active() {
        let ids: Vec<u32> = manager()
            .lock()
            .unwrap()
            .list()
            .iter()
            .filter(|p| p.armed)
            .map(|p| p.id)
            .collect();
        if ids.is_empty() {
            out.line("no armed plugins to move to pool");
            return out.finish();
        }
        let mut moved = 0;
        for id in ids {
            // Drop MIDI subscriptions (threads + core connections); virtual-bus
            // bindings are rig state and are kept. Ignore "no matching connection".
            disconnect_plugin_routes(id);
            let mut mgr = manager().lock().unwrap();
            if mgr.ready(id).is_ok() {
                moved += 1;
            }
            drop(mgr);
            let _ = spaph_audio::disarm(id);
            let _ = close_editor_window(id);
        }
        out.line(format!("moved {} plugin(s) to pool", moved));
        return out.finish();
    }

    let ids: Vec<u32> = manager()
        .lock()
        .unwrap()
        .list()
        .iter()
        .map(|p| p.id)
        .collect();
    if ids.is_empty() {
        out.line("no plugins to unload");
        manager().lock().unwrap().reset_next_id();
        return out.finish();
    }
    let mut unloaded = 0;
    for id in ids {
        match unload_plugin(id) {
            Ok(()) => unloaded += 1,
            Err(e) => out.error(format!("plugin {}: {}", id, e)),
        }
    }
    out.line(format!("unloaded {} plugin(s)", unloaded));
    // Reset ids so a session loaded afterwards gets predictable 1-based ids.
    manager().lock().unwrap().reset_next_id();
    out.finish()
}

/// `plugin <load|list|unload|show|hide|connect|disconnect|preset|param|volume|...> ...`
/// `plugin` subcommands and their handlers.
pub(crate) const ACTIONS: &[(&str, crate::dispatch::CommandHandler)] = &[
    ("load", run_plugin_load),
    ("classes", run_plugin_classes),
    ("scan", run_plugin_scan),
    ("available", run_plugin_available),
    ("fav", run_plugin_fav),
    ("list", run_plugin_list),
    ("connect", run_plugin_connect),
    ("disconnect", run_plugin_disconnect),
    ("unload", run_plugin_unload),
    ("show", run_plugin_show),
    ("hide", run_plugin_hide),
    ("arm", run_plugin_arm),
    ("ready", run_plugin_ready),
    ("toggle", run_plugin_toggle),
    ("preset", run_plugin_preset),
    ("param", run_plugin_param),
    ("gain", run_plugin_gain),
];

/// The handler for a `plugin` subcommand, if it is one.
pub(crate) fn action_handler(name: &str) -> Option<crate::dispatch::CommandHandler> {
    ACTIONS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, handler)| *handler)
}

pub(crate) fn run_plugin(parts: &[String]) -> CommandResult {
    if parts.len() < 2 {
        return Err(CommandError::failed(
            "usage: plugin <load|list|unload|show|hide|connect|disconnect|preset|param|volume> ..."
                .to_string(),
        ));
    }
    match action_handler(&parts[1]) {
        Some(handler) => handler(parts),
        None => Err(CommandError::failed(format!(
            "unknown plugin action: {}",
            parts[1]
        ))),
    }
}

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
    let path = PathBuf::from(path_str);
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
    let loaded = load_plugin(&path, class_id.as_deref(), alias.as_deref(), auto)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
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
    let mut mgr = manager().lock().unwrap();
    let _is_armed = mgr.list().iter().any(|p| p.id == pid && p.armed);
    let res = if target == "armed" {
        mgr.arm(pid, None)
    } else {
        mgr.ready(pid)
    };
    drop(mgr);
    res.map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    if target != "armed" {
        let _ = spaph_audio::disarm(pid);
        disconnect_plugin_routes(pid);
        let _ = close_editor_window(pid);
    }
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
    let mut mgr = manager().lock().unwrap();
    let res = mgr.ready(pid);
    drop(mgr);
    res.map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    let _ = spaph_audio::disarm(pid);
    disconnect_plugin_routes(pid);
    if !keep_editor {
        let _ = close_editor_window(pid);
    } else {
        let _ = open_editor_window(pid);
    }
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
    let mut mgr = manager().lock().unwrap();
    let res = mgr.arm(pid, alias);
    drop(mgr);
    res.map_err(|e| CommandError::failed(format!("error: {}", e)))?;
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
    if manager().lock().unwrap().get_instance(pid).is_some() {
        return Err(CommandError::failed(format!(
            "plugin {} has no open editor",
            pid
        )));
    }
    Err(CommandError::failed(format!(
        "plugin {} not found",
        pid
    )))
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
    )].to_output())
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
    unload_plugin(id).map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!("unloaded {}", id)].to_output())
}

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
    let (Some(src), Some(dst)) = (
        resolve_plugin_arg(&parts[2]),
        resolve_plugin_arg(&parts[3]),
    ) else {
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
    let mgr = manager().lock().unwrap();
    mgr.set_gain(pid, level)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    drop(mgr);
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
            let mgr = manager().lock().unwrap();
            let inst = mgr.get_instance(pid);
            drop(mgr);
            let Some(inst) = inst else {
                return Err(CommandError::failed(format!(
                    "plugin {} not found",
                    pid
                )));
            };
            let inst = inst.lock().unwrap();
            let info = inst.info();
            let mut out = Vec::new();
            for p in &info.params {
                let val = inst.get_param(p.index);
                let name = inst.param_name(p.index);
                out.push(format!(
                    "  [{}] {} = {:.4} (range {}..{})",
                    p.index, name, val, p.min, p.max
                ));
            }
            Ok(out.to_output())
        }
        "get" => {
            if parts.len() < 5 {
                return Err(CommandError::failed(
                    "usage: plugin param get <plugin_id> <index>".to_string(),
                ));
            }
            let (Some(pid), Ok(idx)) =
                (resolve_plugin_arg(&parts[3]), parts[4].parse::<u32>())
            else {
                return Err(CommandError::failed("invalid ids".to_string()));
            };
            let mgr = manager().lock().unwrap();
            let inst = mgr.get_instance(pid);
            drop(mgr);
            let Some(inst) = inst else {
                return Err(CommandError::failed(format!(
                    "plugin {} not found",
                    pid
                )));
            };
            let inst = inst.lock().unwrap();
            let val = inst.get_param(idx);
            Ok(vec![format!("{}", val)].to_output())
        }
        "set" => {
            if parts.len() < 6 {
                return Err(CommandError::failed(
                    "usage: plugin param set <plugin_id> <index> <value>".to_string(),
                ));
            }
            let (Some(pid), Ok(idx), Ok(val)) = (
                resolve_plugin_arg(&parts[3]),
                parts[4].parse::<u32>(),
                parts[5].parse::<f32>(),
            ) else {
                return Err(CommandError::failed("invalid args".to_string()));
            };
            let mgr = manager().lock().unwrap();
            let inst = mgr.get_instance(pid);
            drop(mgr);
            let Some(inst) = inst else {
                return Err(CommandError::failed(format!(
                    "plugin {} not found",
                    pid
                )));
            };
            let mut inst = inst.lock().unwrap();
            inst.set_param(idx, val as f64);
            Ok(vec![format!(
                "set param {} = {} for plugin {}",
                idx, val, pid
            )].to_output())
        }
        other => Err(CommandError::failed(format!(
            "unknown param action: {}",
            other
        ))),
    }
}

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
            let mgr = manager().lock().unwrap();
            let ps = mgr
                .list_presets(pid)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            drop(mgr);
            if ps.is_empty() {
                Ok(vec!["(no presets)".to_string()].to_output())
            } else {
                Ok(ps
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
            let (Some(pid), Ok(preset)) =
                (resolve_plugin_arg(&parts[3]), parts[4].parse::<u32>())
            else {
                return Err(CommandError::failed("invalid ids".to_string()));
            };
            if preset == 0 {
                return Err(CommandError::failed("preset id must be >= 1".to_string()));
            }
            let mut mgr = manager().lock().unwrap();
            mgr.select_preset(pid, (preset - 1) as usize)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            let name = mgr
                .list_presets(pid)
                .ok()
                .and_then(|ps| ps.get((preset - 1) as usize).cloned())
                .unwrap_or_default();
            drop(mgr);
            Ok(vec![format!(
                "selected preset {} for plugin {}: {}",
                preset, pid, name
            )].to_output())
        }
        "scan" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin preset scan <dir>".to_string(),
                ));
            }
            let dir = resolve_against_working_dir(Path::new(&parts[3]));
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
            let file = resolve_relative_to_script(&PathBuf::from(&parts[4]));
            let file = resolve_against_working_dir(&file);
            let mgr = manager().lock().unwrap();
            let inst = mgr.get_instance(pid);
            drop(mgr);
            let Some(inst) = inst else {
                return Err(CommandError::failed(format!(
                    "plugin {} not found",
                    pid
                )));
            };
            let mut inst = inst.lock().unwrap();
            inst.load_preset_file(&file)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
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
            let file = resolve_against_working_dir(Path::new(&parts[4]));
            let mgr = manager().lock().unwrap();
            let inst = mgr.get_instance(pid);
            drop(mgr);
            let Some(inst) = inst else {
                return Err(CommandError::failed(format!(
                    "plugin {} not found",
                    pid
                )));
            };
            let inst = inst.lock().unwrap();
            inst.save_preset_file(&file)
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            Ok(vec![format!("saved preset {}", file.display())].to_output())
        }
        other => Err(CommandError::failed(format!(
            "unknown preset action: {}",
            other
        ))),
    }
}

/// `plugin fav <add|remove|list> ...`
pub(crate) fn run_plugin_fav(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin fav <add|remove|list> ...".to_string(),
        ));
    }
    match parts[2].as_str() {
        "add" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin fav add <name-or-path>".to_string(),
                ));
            }
            fav_add(&parts[3]).map_err(|e| CommandError::failed(format!("error: {}", e))).to_output()
        }
        "remove" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: plugin fav remove <name-or-path>".to_string(),
                ));
            }
            fav_remove(&parts[3]).map_err(|e| CommandError::failed(format!("error: {}", e))).to_output()
        }
        "list" => fav_list()
            .map_err(|e| CommandError::failed(format!("error: {}", e)))
            .to_output(),
        _ => Err(CommandError::failed(
            "usage: plugin fav <add|remove|list>".to_string(),
        )),
    }
}

/// `plugin scan`
pub(crate) fn run_plugin_scan(_parts: &[String]) -> CommandResult {
    let out = scan_plugins().map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    out.finish()
}

/// `plugin available [pattern]`
pub(crate) fn run_plugin_available(parts: &[String]) -> CommandResult {
    let pattern = parts.get(2).map(|s| s.as_str());
    list_available(pattern).map_err(|e| CommandError::failed(format!("error: {}", e))).to_output()
}

/// `plugin classes <path>`
pub(crate) fn run_plugin_classes(parts: &[String]) -> CommandResult {
    if parts.len() < 3 {
        return Err(CommandError::failed(
            "usage: plugin classes <path>".to_string(),
        ));
    }
    let path = resolve_against_working_dir(Path::new(&parts[2]));
    let classes = spaph_vst3::list_classes(&path)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    let mut out = vec![format!("{} classes:", classes.len())];
    for (name, cid) in classes {
        out.push(format!("  {}  ({})", name, cid));
    }
    Ok(out.to_output())
}

/// `plugin list [fav|avail|pool|all|armed]`
pub(crate) fn run_plugin_list(parts: &[String]) -> CommandResult {
    let sub = parts.get(2).map(|s| s.as_str());
    let pattern = parts.get(3).map(|s| s.as_str());
    if sub == Some("fav") {
        return fav_list().map_err(|e| CommandError::failed(format!("error: {}", e))).to_output();
    }
    if sub == Some("avail") {
        return list_available(pattern)
            .map_err(|e| CommandError::failed(format!("error: {}", e)))
            .to_output();
    }
    if sub == Some("pool") {
        let mgr = manager().lock().unwrap();
        let list = mgr.list_pool();
        drop(mgr);
        if list.is_empty() {
            return Ok(vec!["(no pooled plugins)".to_string()].to_output());
        }
        return Ok(list
            .iter()
            .map(|p| format!("  #{} {}", p.id, p.name))
            .collect::<Vec<_>>()
            .to_output());
    }
    if sub == Some("all") {
        let mgr = manager().lock().unwrap();
        let list = mgr.list();
        drop(mgr);
        if list.is_empty() {
            return Ok(vec!["(no plugins loaded)".to_string()].to_output());
        }
        return Ok(list
            .iter()
            .map(|p| {
                format!(
                    "  #{} {}{}",
                    p.id,
                    p.name,
                    if p.armed { " (armed)" } else { " (pool)" }
                )
            })
            .collect::<Vec<_>>()
            .to_output());
    }
    if sub.is_none() || sub == Some("armed") {
        let mgr = manager().lock().unwrap();
        let list: Vec<_> = mgr.list().into_iter().filter(|p| p.armed).collect();
        // snapshot midi connections and audio armed status
        let midi_info: Vec<(u32, Vec<spaph_types::MidiConnection>)> = list
            .iter()
            .map(|p| (p.id, midi_router().routes_for(p.id)))
            .collect();
        let audio_armed = spaph_audio::active_ids();
        drop(mgr);
        if list.is_empty() {
            return Ok(vec!["(no armed plugins)".to_string()].to_output());
        }
        let mut out = Vec::new();
        for p in list {
            let midi = midi_info
                .iter()
                .find(|(id, _)| *id == p.id)
                .map(|(_, c)| c.clone())
                .unwrap_or_default();
            let midi_str = if midi.is_empty() {
                "none".to_string()
            } else {
                midi.iter()
                    .map(|c| {
                        let mut s = format!("{}", c.port);
                        if let Some(ch) = c.channel {
                            s.push_str(&format!(" (ch{})", ch));
                        } else {
                            s.push_str(" (all)");
                        }
                        if let Some((lo, hi)) = c.note_range {
                            s.push_str(&format!(
                                " notes {}-{}",
                                note_name(lo),
                                note_name(hi)
                            ));
                        }
                        match c.event_filter {
                            MidiEventFilter::NotesOnly => s.push_str(" NOCC"),
                            MidiEventFilter::CcOnly => s.push_str(" CC"),
                            MidiEventFilter::All => {}
                        }
                        s
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let audio_str = if audio_armed.contains(&p.id) {
                spaph_audio::device_name(spaph_audio::get_device_index())
                    .unwrap_or_else(|| "default".to_string())
            } else {
                "no".to_string()
            };
            let alias_str = p
                .alias
                .as_ref()
                .map(|a| format!(" as {}", a))
                .unwrap_or_default();
            let input_str = p
                .input_from
                .map(|s| format!(" | input: #{}", s))
                .unwrap_or_default();
            out.push(format!(
                "  #{}{} {} ({:?}) - {} params{} | midi: {} | audio: {}",
                p.id,
                alias_str,
                p.name,
                p.format,
                p.num_params,
                input_str,
                midi_str,
                audio_str
            ));
        }
        return Ok(out.to_output());
    }
    Ok(Vec::new().to_output())
}

