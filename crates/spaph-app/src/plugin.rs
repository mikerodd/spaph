//! Plugin graph and teardown use cases.
//!
//! These functions coordinate the plugin manager with the audio graph and MIDI
//! router. Editor windows stay in `spaph-cli`.

use crate::midi::{connect_midi, midi_bindings};
use crate::plugins::PluginIdentity;
use crate::{
    AppResult, EditorAction, connect_plugin_to_audio, manager, midi_router, plugin_index_path,
};
use spaph_midi_router::RouteFilter;
use spaph_types::{MidiEventFilter, PluginFormat, SpaphError};
use std::path::{Path, PathBuf};

/// Add plugin `id` to the audio graph without mixing it to the output (it only feeds
/// others).
fn attach_to_graph(id: u32) {
    let handles = {
        let mgr = manager().lock().unwrap();
        (
            mgr.get_instance(id),
            mgr.get_gain_handle(id),
            mgr.get_midi_queue(id),
        )
    };
    if let (Some(inst), Some(gain), Some(queue)) = handles {
        let _ = spaph_audio::attach(id, inst, gain, queue, false);
    }
}

/// `plugin connect <src> <dst>`: validate in the manager, then add both ends to the graph.
pub fn connect_plugins(src: u32, dst: u32) -> AppResult<()> {
    manager().lock().unwrap().connect(src, dst)?;
    attach_to_graph(src);
    attach_to_graph(dst);
    Ok(())
}

/// `plugin disconnect <dst>`: remove the input link of `dst`.
pub fn disconnect_plugin(dst: u32) -> AppResult<()> {
    manager().lock().unwrap().disconnect(dst)?;
    Ok(())
}

/// Stop a plugin's MIDI routes (unload, or return to the pool). A plugin with no MIDI
/// input has nothing to stop, which is not an error here.
pub fn disconnect_plugin_routes(plugin_id: u32) {
    let _ = midi_router().disconnect(&RouteFilter {
        plugin_id: Some(plugin_id),
        ..Default::default()
    });
}

/// Remove a plugin from every owner: MIDI routes, plugin manager, audio graph.
///
/// The editor window must be closed by the caller before this runs.
pub fn unload_plugin(id: u32) -> AppResult<()> {
    disconnect_plugin_routes(id);
    manager().lock().unwrap().unload(id)?;
    spaph_audio::detach(id);
    crate::presets::clear_plugin_preset_state(id);
    Ok(())
}

/// One MIDI route as shown in the plugin view.
#[derive(Clone, Debug)]
pub struct MidiRouteView {
    pub port: String,
    /// Real device bound to this virtual bus, if any.
    pub device: Option<String>,
    pub channel: Option<u8>,
    pub note_range: Option<(u8, u8)>,
    pub transpose: Option<i8>,
    pub event_filter: String,
}

/// A loaded plugin plus its live audio/MIDI state, for the console and web API.
#[derive(Clone, Debug)]
pub struct PluginView {
    pub id: u32,
    pub plugin_id: String,
    pub name: String,
    pub alias: Option<String>,
    pub format: String,
    pub armed: bool,
    pub num_params: usize,
    pub gain: f32,
    pub input_from: Option<u32>,
    pub audio_armed: bool,
    pub audio_output: Option<String>,
    pub midi_connections: Vec<MidiRouteView>,
}

fn view_of(summary: &crate::plugins::PluginSummary) -> PluginView {
    let midi_connections = crate::midi_router()
        .routes_for(summary.id)
        .into_iter()
        .map(|c| MidiRouteView {
            device: crate::midi_router().binding(&c.port),
            port: c.port,
            channel: c.channel,
            note_range: c.note_range,
            transpose: c.transpose,
            event_filter: format!("{:?}", c.event_filter),
        })
        .collect();
    let gain = summary.gain;
    let audio_armed = spaph_audio::active_ids().contains(&summary.id);
    let audio_output = audio_armed.then(|| {
        spaph_audio::device_name(spaph_audio::get_device_index())
            .unwrap_or_else(|| "default".to_string())
    });
    let path = summary.path.to_string_lossy();
    let plugin_id = crate::read_plugin_index()
        .into_iter()
        .find(|e| e.get("path").and_then(|v| v.as_str()) == Some(path.as_ref()))
        .and_then(|e| e.get("web_id").and_then(|v| v.as_str()).map(str::to_string))
        .unwrap_or_else(|| crate::web_plugin_id(&path, None::<&str>));
    PluginView {
        id: summary.id,
        plugin_id,
        name: summary.name.clone(),
        alias: summary.alias.clone(),
        format: format!("{:?}", summary.format),
        armed: summary.armed,
        num_params: summary.num_params,
        gain,
        input_from: summary.input_from,
        audio_armed,
        audio_output,
        midi_connections,
    }
}

/// Resolve a plugin id or alias.
pub fn resolve_plugin(token: &str) -> Option<u32> {
    manager().lock().unwrap().resolve(token)
}

/// One plugin's level-meter reading.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeterView {
    pub id: u32,
    pub rms: f32,
    pub peak: f32,
    pub clip: bool,
}

/// Current meter readings for plugins in the audio graph.
pub fn meter_snapshot() -> Vec<MeterView> {
    spaph_audio::meters()
        .into_iter()
        .map(|(id, m)| MeterView {
            id,
            rms: m.rms,
            peak: m.peak,
            clip: m.clip,
        })
        .collect()
}

/// Replace legacy positional aliases (`p1`, `p2`, …) and fill missing ones with
/// readable plugin names. Called after a session load.
pub fn normalize_plugin_aliases() -> usize {
    manager().lock().unwrap().normalize_aliases()
}

/// Whether a plugin with this id is loaded.
pub fn has_plugin(id: u32) -> bool {
    manager().lock().unwrap().list().iter().any(|p| p.id == id)
}

/// Views of the pooled plugins, in pool order.
pub fn pool_plugin_views() -> Vec<PluginView> {
    manager()
        .lock()
        .unwrap()
        .list_pool()
        .iter()
        .map(view_of)
        .collect()
}

/// Views of every loaded plugin, armed or pooled.
pub fn all_plugin_views() -> Vec<PluginView> {
    manager()
        .lock()
        .unwrap()
        .list()
        .iter()
        .map(view_of)
        .collect()
}

/// The view of one loaded plugin, armed or pooled.
pub fn plugin_view(id: u32) -> Option<PluginView> {
    let summary = manager()
        .lock()
        .unwrap()
        .list()
        .into_iter()
        .find(|p| p.id == id)?;
    Some(view_of(&summary))
}

/// Views of the plugins currently armed, in manager order.
pub fn armed_plugin_views() -> Vec<PluginView> {
    manager()
        .lock()
        .unwrap()
        .list_armed()
        .iter()
        .map(view_of)
        .collect()
}

/// Default MIDI/audio connections made after loading a plugin (`auto`).
#[derive(Default)]
pub struct DefaultConnections {
    pub lines: Vec<String>,
    /// Diagnostics in order: `(message, sets_failure)`.
    pub diagnostics: Vec<(String, bool)>,
}

/// Virtual MIDI bus used by auto-connect.
pub const AUTO_MIDI_BUS: &str = "midi1";

/// Connect a freshly loaded plugin to `midi1` (when it is bound to a device)
/// and to the current audio output.
pub fn connect_auto(id: u32) -> DefaultConnections {
    let mut out = DefaultConnections::default();
    let bound = midi_bindings()
        .into_iter()
        .find(|b| b.bus == AUTO_MIDI_BUS)
        .and_then(|b| b.device);
    match bound {
        Some(device) => {
            let report = connect_midi(
                AUTO_MIDI_BUS.to_string(),
                id,
                None,
                None,
                MidiEventFilter::All,
                None,
            );
            out.lines.extend(report.lines);
            if let Some(warning) = report.warning {
                out.diagnostics.push((warning, false));
            }
            if let Some(error) = report.error {
                out.diagnostics.push((error.to_string(), true));
            }
            out.lines
                .push(format!("  midi: {} via {}", AUTO_MIDI_BUS, device));
        }
        None => out.diagnostics.push((
            format!(
                "warning: {} is not bound to a MIDI device; MIDI not connected",
                AUTO_MIDI_BUS
            ),
            false,
        )),
    }
    match connect_plugin_to_audio(id) {
        Ok(name) => out.lines.push(format!("  audio: connected to {}", name)),
        Err(e) => out
            .diagnostics
            .push((format!("warning: audio not connected: {}", e), false)),
    }
    out
}

/// A plugin made available to the caller, either freshly loaded or taken from the
/// scene pool.
pub struct LoadedPluginInfo {
    pub id: u32,
    pub name: String,
    pub vendor: String,
    pub format: PluginFormat,
    pub num_inputs: u32,
    pub num_outputs: u32,
    pub num_params: usize,
    /// True when the instance came from the scene pool. Informational
    /// only: loading behaves the same as a fresh load (metadata, editor).
    pub from_pool: bool,
    pub editor: EditorAction,
}

/// Load a plugin, or take it from the scene pool. Resolves a bare name through the
/// scanned plugin index.
pub fn load_plugin(
    path: &Path,
    class_id: Option<&str>,
    alias: Option<&str>,
) -> AppResult<LoadedPluginInfo> {
    if crate::scene().is_active() {
        let path = path.to_path_buf();
        let identity = PluginIdentity {
            path: path.clone(),
            class_id: class_id.map(|s| s.to_string()),
        };
        let mut mgr = manager().lock().unwrap();
        let id = mgr.pop_pool(&identity).ok_or_else(|| {
            SpaphError::Plugin(format!("no pooled plugin for {}", path.display()))
        })?;
        mgr.arm(id, alias)?;
        let summary = mgr.list().into_iter().find(|s| s.id == id);
        let instance = mgr.get_instance(id);
        drop(mgr);
        if let Some(inst) = instance {
            let _ = inst.lock().unwrap().activate();
        }
        // A pool pop is just a faster load of an existing instance: report
        // the same metadata and open the editor, exactly like a fresh load.
        return Ok(LoadedPluginInfo {
            id,
            name: summary.as_ref().map(|s| s.name.clone()).unwrap_or_default(),
            vendor: summary
                .as_ref()
                .map(|s| s.vendor.clone())
                .unwrap_or_default(),
            format: summary
                .as_ref()
                .map(|s| s.format)
                .unwrap_or(PluginFormat::Vst2),
            num_inputs: summary.as_ref().map(|s| s.num_inputs).unwrap_or(0),
            num_outputs: summary.as_ref().map(|s| s.num_outputs).unwrap_or(0),
            num_params: summary.map(|s| s.num_params).unwrap_or(0),
            from_pool: true,
            editor: EditorAction::Open(id),
        });
    }

    // Allow loading by name from the scanned index.
    let (path, class_id): (PathBuf, Option<String>) =
        if !path.exists() && path.components().count() == 1 {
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
                None => (path.to_path_buf(), class_id.map(|s| s.to_string())),
            }
        } else {
            (path.to_path_buf(), class_id.map(|s| s.to_string()))
        };

    tracing::info!("load: calling plugin loader for {}", path.display());
    let id =
        manager()
            .lock()
            .unwrap()
            .load_as_with_class(&path, alias, class_id.as_deref(), true)?;
    tracing::info!("load: plugin registered as #{}", id);
    let summary = manager()
        .lock()
        .unwrap()
        .list()
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| SpaphError::Plugin(format!("plugin {} was not registered", id)))?;
    if let Some(inst) = manager().lock().unwrap().get_instance(id) {
        let _ = inst.lock().unwrap().activate();
    }
    Ok(LoadedPluginInfo {
        id,
        name: summary.name,
        vendor: summary.vendor,
        format: summary.format,
        num_inputs: summary.num_inputs,
        num_outputs: summary.num_outputs,
        num_params: summary.num_params,
        from_pool: false,
        editor: EditorAction::Open(id),
    })
}

/// `plugin arm <id> [as <alias>]`: put an instance back in service.
pub fn arm_plugin(id: u32, alias: Option<&str>) -> AppResult<()> {
    manager().lock().unwrap().arm(id, alias)?;
    Ok(())
}

/// `plugin ready <id> [show]`: return an instance to the pool, dropping its audio
/// mix and MIDI routes. `show_editor` keeps (or reopens) its editor.
pub fn ready_plugin(id: u32, show_editor: bool) -> AppResult<EditorAction> {
    manager().lock().unwrap().ready(id)?;
    let _ = spaph_audio::disarm(id);
    disconnect_plugin_routes(id);
    crate::presets::clear_plugin_preset_state(id);
    Ok(if show_editor {
        EditorAction::Open(id)
    } else {
        EditorAction::Close(id)
    })
}

/// `plugin toggle <id> [armed|ready]`: the target defaults to `ready`, matching
/// the command semantics (anything other than `armed` readies the plugin).
pub fn toggle_plugin(id: u32, target: &str) -> AppResult<EditorAction> {
    if target == "armed" {
        manager().lock().unwrap().arm(id, None)?;
        Ok(EditorAction::None)
    } else {
        ready_plugin(id, false)
    }
}

/// Ids of plugins currently armed (in service, not pooled).
pub fn armed_ids() -> Vec<u32> {
    manager()
        .lock()
        .unwrap()
        .list()
        .iter()
        .filter(|p| p.armed)
        .map(|p| p.id)
        .collect()
}

/// Ids of every loaded plugin, armed or pooled.
pub fn all_ids() -> Vec<u32> {
    manager()
        .lock()
        .unwrap()
        .list()
        .iter()
        .map(|p| p.id)
        .collect()
}

/// Reset the id counter when no plugins remain (after `plugin unload all`).
pub fn reset_next_id() {
    manager().lock().unwrap().reset_next_id();
}

/// Return plugin `id` to the scene pool: drop its MIDI routes and audio mix, then
/// mark it ready. The caller closes its editor. Returns whether the manager accepted it.
pub fn move_to_pool(id: u32) -> bool {
    disconnect_plugin_routes(id);
    let moved = manager().lock().unwrap().ready(id).is_ok();
    let _ = spaph_audio::disarm(id);
    if moved {
        crate::presets::clear_plugin_preset_state(id);
    }
    moved
}

/// One plugin parameter with its current value, for `plugin param list`.
pub struct ParamView {
    pub index: u32,
    pub name: String,
    pub value: f64,
    pub min: f64,
    pub max: f64,
}

fn instance(
    id: u32,
) -> AppResult<std::sync::Arc<std::sync::Mutex<Box<dyn spaph_plugin::PluginInstance>>>> {
    manager()
        .lock()
        .unwrap()
        .get_instance(id)
        .ok_or_else(|| crate::AppError::not_found(format!("plugin {} not found", id)))
}

/// `plugin gain <id> <level>`: set the host-side output gain.
pub fn set_plugin_gain(id: u32, level: f32) -> AppResult<()> {
    manager().lock().unwrap().set_gain(id, level)?;
    Ok(())
}

/// `plugin param list <id>`.
pub fn list_parameters(id: u32) -> AppResult<Vec<ParamView>> {
    let inst = instance(id)?;
    let inst = inst.lock().unwrap();
    let params = inst.info().params.clone();
    Ok(params
        .iter()
        .map(|p| ParamView {
            index: p.index,
            name: inst.param_name(p.index),
            value: inst.get_param(p.index),
            min: p.min,
            max: p.max,
        })
        .collect())
}

/// `plugin param get <id> <index>`.
pub fn get_parameter(id: u32, index: u32) -> AppResult<f64> {
    let inst = instance(id)?;
    Ok(inst.lock().unwrap().get_param(index))
}

/// `plugin param set <id> <index> <value>`.
pub fn set_parameter(id: u32, index: u32, value: f64) -> AppResult<()> {
    let inst = instance(id)?;
    inst.lock().unwrap().set_param(index, value);
    Ok(())
}

/// `plugin preset list <id>`.
pub fn list_presets(id: u32) -> AppResult<Vec<String>> {
    Ok(manager().lock().unwrap().list_presets(id)?)
}

/// `plugin preset select <id> <index>` (0-based); returns the selected name.
pub fn select_preset(id: u32, index: usize) -> AppResult<String> {
    let mut mgr = manager().lock().unwrap();
    mgr.select_preset(id, index)?;
    Ok(mgr
        .list_presets(id)
        .ok()
        .and_then(|ps| ps.get(index).cloned())
        .unwrap_or_default())
}

/// `plugin preset load <id> <file>`.
pub fn load_preset(id: u32, path: &Path) -> AppResult<()> {
    instance(id)?.lock().unwrap().load_preset_file(path)?;
    Ok(())
}

/// `plugin preset save <id> <file>`.
pub fn save_preset(id: u32, path: &Path) -> AppResult<()> {
    instance(id)?.lock().unwrap().save_preset_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_unknown_plugin_is_an_error() {
        assert!(ready_plugin(9999, false).is_err());
    }

    #[test]
    fn arm_unknown_plugin_is_an_error() {
        assert!(arm_plugin(9999, None).is_err());
    }

    #[test]
    fn toggle_unknown_plugin_is_an_error() {
        assert!(toggle_plugin(9999, "ready").is_err());
        assert!(toggle_plugin(9999, "armed").is_err());
    }

    #[test]
    fn connect_auto_without_midi1_binding_skips_midi() {
        // Tests start with no real device bound to midi1.
        let out = connect_auto(9999);
        assert!(
            out.lines.iter().all(|line| !line.contains("midi:")),
            "no MIDI route without a bound device"
        );
        assert!(
            out.diagnostics
                .iter()
                .any(|(message, failed)| message.contains("midi1") && !*failed),
            "a non-fatal warning explains the skipped MIDI connection"
        );
    }
}
