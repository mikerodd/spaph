//! Plugin graph and teardown use cases.
//!
//! These functions coordinate the plugin manager with the audio graph and MIDI
//! router. Editor windows stay in `spaph-cli`.

use crate::{manager, midi_router};
use spaph_midi_router::RouteFilter;
use spaph_types::Result;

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
pub fn connect_plugins(src: u32, dst: u32) -> Result<()> {
    manager().lock().unwrap().connect(src, dst)?;
    attach_to_graph(src);
    attach_to_graph(dst);
    Ok(())
}

/// `plugin disconnect <dst>`: remove the input link of `dst`.
pub fn disconnect_plugin(dst: u32) -> Result<()> {
    manager().lock().unwrap().disconnect(dst)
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
pub fn unload_plugin(id: u32) -> Result<()> {
    disconnect_plugin_routes(id);
    manager().lock().unwrap().unload(id)?;
    spaph_audio::detach(id);
    Ok(())
}
