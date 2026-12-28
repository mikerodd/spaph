//! MIDI buses, routing commands, and the interactive listener.

use crate::*;
use spaph_midi::resolve_midi_device_token;
use spaph_midi_router::{parse_midi_channel, parse_note_range};

mod commands;
mod connect;
mod listen;

pub(crate) use listen::midi_listen;

#[cfg(test)]
mod tests;

/// Virtual MIDI buses (`midi1`..`midiN`) and their routes. Scripts and sessions only
/// ever name the virtual bus; the binding is rig-level state (like the current audio
/// device) and is never written into a session. Bindings survive `disconnect midi` and
/// session/scene loads; routes (bus -> plugin) do not.
pub(crate) fn midi_router() -> &'static MidiRouter {
    spaph_app::midi_router()
}

/// Set the number of virtual MIDI devices from the startup configuration.
pub(crate) fn init_virtual_midi_devices(count: usize) {
    midi_router().set_bus_count(count);
}

/// The configured virtual buses and what each is bound to (`midi list`, `midi device`).
pub(crate) fn virtual_midi_lines() -> Vec<String> {
    let router = midi_router();
    let mut lines = vec!["virtual midi devices:".to_string()];
    let count = router.bus_count();
    if count == 0 {
        lines.push("  (none configured)".to_string());
        return lines;
    }
    for i in 1..=count {
        let name = format!("midi{i}");
        match router.binding(&name) {
            Some(device) => lines.push(format!("  [{name}] \"{device}\"")),
            None => lines.push(format!("  [{name}] (not connected)")),
        }
    }
    lines
}

pub(crate) fn midi_connect(
    bus: String,
    plugin_id: u32,
    channel: Option<u8>,
    note_range: Option<(u8, u8)>,
    event_filter: MidiEventFilter,
    transpose: Option<i8>,
) -> CommandResult {
    let report =
        spaph_app::connect_midi(bus, plugin_id, channel, note_range, event_filter, transpose);
    if let Some(error) = report.error {
        return Err(CommandError::failed(error.to_string()).with_output(report.lines));
    }
    if let Some(warning) = report.warning {
        return Err(CommandError::warning(warning).with_output(report.lines));
    }
    Ok(report.lines.to_output())
}

pub(crate) fn bind_virtual_midi_device(bus: &str, device: &str) -> CommandResult {
    spaph_app::bind_midi_bus(bus, device)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!(
        "virtual midi device {} connected to '{}'",
        bus, device
    )]
    .to_output())
}

/// Stop every route. Bindings are rig state and are kept.
pub(crate) fn disconnect_all_midi() {
    spaph_app::disconnect_all_midi();
}

/// Stop the routes matching `filter`, reporting the outcome as `midi disconnect` does.
pub(crate) fn disconnect_midi_routes(filter: RouteFilter) -> CommandResult {
    midi_router()
        .disconnect(&filter)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec!["midi disconnected".to_string()].to_output())
}

/// `midi <list|listen|connect|disconnect|device|stats|transpose> ...`
pub(crate) fn run_midi(parts: &[String]) -> CommandResult {
    if parts.len() < 2 {
        return Err(CommandError::failed(
            "usage: midi <list|listen|connect|disconnect|device|stats|transpose> ...".to_string(),
        ));
    }
    match parts[1].as_str() {
        "list" => commands::run_midi_list(parts),
        "listen" => commands::run_midi_listen(parts),
        "connect" => connect::run_midi_connect(parts),
        "disconnect" => commands::run_midi_disconnect(parts),
        "device" => commands::run_midi_device(parts),
        "stats" => commands::run_midi_stats(parts),
        "transpose" => commands::run_midi_transpose(parts),
        other => Err(CommandError::failed(format!(
            "unknown midi action: {}",
            other
        ))),
    }
}
