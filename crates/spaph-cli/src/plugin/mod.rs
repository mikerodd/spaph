//! Plugin instance commands and their lifecycle helpers.

use crate::*;

mod connections;
mod lifecycle;
mod misc;
mod presets;

pub(crate) use connections::*;
pub(crate) use lifecycle::*;
pub(crate) use misc::*;
pub(crate) use presets::*;

/// Resolve a plugin argument (numeric id or alias) to an id. Takes the manager lock, so it must
/// not be called while the lock is already held.
pub(crate) fn resolve_plugin_arg(token: &str) -> Option<u32> {
    spaph_app::resolve_plugin(token)
}

/// Apply an editor effect returned by the application layer. Must run on the
/// console thread, which owns the editor windows.
pub(crate) fn apply_editor_action(action: spaph_app::EditorAction) {
    match action {
        spaph_app::EditorAction::None => {}
        spaph_app::EditorAction::Open(id) => {
            let _ = open_editor_window(id);
        }
        spaph_app::EditorAction::Close(id) => {
            let _ = close_editor_window(id);
        }
    }
}

/// Apply a load's editor effect, reporting the outcome on the output.
/// Shared by fresh and pooled loads, which behave the same.
fn apply_editor_output(action: spaph_app::EditorAction, out: &mut OutputBuffer) {
    // Show the plugin editor by default, like `plugin show`. Failure (no GUI, or no display)
    // must not fail the load itself.
    match action {
        spaph_app::EditorAction::Open(pid) => match open_editor_window(pid) {
            Ok(()) => {
                // Service the new window once immediately so it is painted without waiting for the
                // next console-loop tick.
                pump_editors();
                out.line(format!(
                    "editor opened for plugin {} (plugin hide {} closes it)",
                    pid, pid
                ));
            }
            Err(e) => out.warning(format!(
                "warning: could not open editor for plugin {}: {}",
                pid, e
            )),
        },
        spaph_app::EditorAction::Close(pid) => {
            close_editor_window(pid);
        }
        spaph_app::EditorAction::None => {}
    }
}

pub(crate) fn load_plugin(
    path: &Path,
    class_id: Option<&str>,
    alias: Option<&str>,
    auto: bool,
) -> std::result::Result<LoadedPlugin, CommandError> {
    let mut out = OutputBuffer::default();
    let info = spaph_app::load_plugin(path, class_id, alias)?;
    let id = info.id;
    if info.from_pool {
        out.line(format!(
            "armed plugin #{}{}",
            id,
            alias.map(|a| format!(" as {}", a)).unwrap_or_default()
        ));
        apply_editor_output(info.editor, &mut out);
        return Ok(LoadedPlugin { output: out });
    }
    out.line(format!("Loaded plugin #{}: {}", id, info.name));
    out.line(format!("Vendor:  {}", info.vendor));
    out.line(format!("Format:  {:?}", info.format));
    out.line(format!("Inputs:  {}", info.num_inputs));
    out.line(format!("Outputs: {}", info.num_outputs));
    out.line(format!("Params:  {}", info.num_params));
    apply_editor_output(info.editor, &mut out);
    // Auto-connect defaults only when explicitly requested (`auto`), so scripts and
    // interactive loads are consistent: connections are opt-in.
    if auto {
        let connections = spaph_app::connect_auto(id);
        for line in connections.lines {
            out.line(line);
        }
        for (message, failed) in connections.diagnostics {
            if failed {
                out.error(message);
            } else {
                out.warning(message);
            }
        }
    }
    Ok(LoadedPlugin { output: out })
}

/// Unload one plugin: close its editor, then remove it from every owner.
/// The manager lock must not be held by the caller, since the MIDI teardown takes it.
pub(crate) fn unload_plugin(id: u32) -> std::result::Result<(), String> {
    // The editor window uses the plugin, so close it first.
    close_editor_window(id);
    spaph_app::unload_plugin(id).map_err(|e| e.to_string())
}

/// `plugin unload all`: unload every plugin, reporting each failure.
pub(crate) fn unload_all_plugins() -> CommandResult {
    let mut out = OutputBuffer::default();
    if state::scene().is_active() {
        let ids = spaph_app::armed_ids();
        if ids.is_empty() {
            out.line("no armed plugins to move to pool");
            return out.finish();
        }
        let mut moved = 0;
        for id in ids {
            // Drop MIDI subscriptions (threads + core connections); virtual-bus
            // bindings are rig state and are kept. Ignore "no matching connection".
            if spaph_app::move_to_pool(id) {
                moved += 1;
            }
            let _ = close_editor_window(id);
        }
        out.line(format!("moved {} plugin(s) to pool", moved));
        return out.finish();
    }

    let ids = spaph_app::all_ids();
    if ids.is_empty() {
        out.line("no plugins to unload");
        spaph_app::reset_next_id();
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
    spaph_app::reset_next_id();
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
