//! MIDI route use cases shared by the console, defaults and web API.

use crate::{manager, midi_router};
use spaph_midi_router::{ConnectError, Connected, RouteSpec};
use spaph_types::MidiEventFilter;

/// Outcome of a `midi connect`: output lines plus at most one diagnostic.
#[derive(Default)]
pub struct MidiConnectReport {
    pub lines: Vec<String>,
    /// A non-fatal problem (route created with a conflict warning).
    pub warning: Option<String>,
    /// A fatal problem; the route was not created.
    pub error: Option<String>,
}

/// Connect a virtual MIDI bus to a plugin, optionally filtered.
pub fn connect_midi(
    bus: String,
    plugin_id: u32,
    channel: Option<u8>,
    note_range: Option<(u8, u8)>,
    event_filter: MidiEventFilter,
    transpose: Option<i8>,
) -> MidiConnectReport {
    let queue = manager().lock().unwrap().get_midi_queue(plugin_id);
    let Some(queue) = queue else {
        return MidiConnectReport {
            error: Some(format!("plugin {} not found", plugin_id)),
            ..Default::default()
        };
    };
    let spec = RouteSpec {
        bus: bus.clone(),
        plugin_id,
        queue,
        channel,
        note_range,
        event_filter,
        transpose,
    };
    match midi_router().connect(spec) {
        Ok(Connected::Added { device }) => MidiConnectReport {
            lines: vec![format!(
                "midi connected (virtual device {} via '{}') to plugin {}",
                bus, device, plugin_id
            )],
            ..Default::default()
        },
        Ok(Connected::Updated) => MidiConnectReport {
            lines: vec![format!(
                "midi connection updated (port {}) for plugin {}",
                bus, plugin_id
            )],
            ..Default::default()
        },
        Err(ConnectError::Bus(m)) => MidiConnectReport {
            error: Some(m),
            ..Default::default()
        },
        Err(ConnectError::Open(m)) => MidiConnectReport {
            error: Some(format!("error: {}", m)),
            ..Default::default()
        },
        Err(ConnectError::Conflict(m)) => MidiConnectReport {
            warning: Some(format!("warning: {}", m)),
            ..Default::default()
        },
    }
}

/// Stop every route. Bindings are rig state and are kept.
pub fn disconnect_all_midi() {
    midi_router().disconnect_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_unknown_plugin_reports_an_error() {
        let report = connect_midi(
            "midi1".to_string(),
            9999,
            None,
            None,
            MidiEventFilter::All,
            None,
        );
        assert_eq!(report.error.as_deref(), Some("plugin 9999 not found"));
        assert!(report.warning.is_none());
        assert!(report.lines.is_empty());
    }
}
