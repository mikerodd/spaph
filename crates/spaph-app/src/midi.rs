//! MIDI route use cases shared by the console, defaults and web API.

use crate::{AppError, AppResult, manager, midi_router};
use spaph_midi_router::{ConnectError, Connected, RouteFilter, RouteSpec};
use spaph_types::MidiEventFilter;

/// Outcome of a `midi connect`: output lines plus at most one diagnostic.
#[derive(Default)]
pub struct MidiConnectReport {
    pub lines: Vec<String>,
    /// A non-fatal problem (route created with a conflict warning).
    pub warning: Option<String>,
    /// A fatal problem; the route was not created.
    pub error: Option<AppError>,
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
            error: Some(AppError::not_found(format!(
                "plugin {} not found",
                plugin_id
            ))),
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
            error: Some(AppError::invalid(m)),
            ..Default::default()
        },
        Err(ConnectError::Open(m)) => MidiConnectReport {
            error: Some(AppError::invalid(format!("error: {}", m))),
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

/// Stop one route, identified exactly by bus, plugin and channel.
/// `channel: None` targets the all-channels route.
pub fn disconnect_midi_route(bus: &str, plugin_id: u32, channel: Option<u8>) -> AppResult<()> {
    midi_router()
        .disconnect(&RouteFilter {
            bus: Some(bus.to_string()),
            plugin_id: Some(plugin_id),
            channel,
            channel_exact: true,
        })
        .map_err(AppError::invalid)
}

/// Replace the route matching `bus` + `channel`, restoring the old one if the
/// new route cannot be created.
pub fn replace_midi_route(
    bus: String,
    plugin_id: u32,
    channel: Option<u8>,
    note_range: Option<(u8, u8)>,
    event_filter: MidiEventFilter,
    transpose: Option<i8>,
) -> MidiConnectReport {
    let previous = midi_router()
        .routes_for(plugin_id)
        .into_iter()
        .find(|c| c.port == bus && c.channel == channel);
    if previous.is_some() {
        let _ = midi_router().disconnect(&RouteFilter {
            bus: Some(bus.clone()),
            plugin_id: Some(plugin_id),
            channel,
            channel_exact: true,
        });
    }
    let report = connect_midi(bus, plugin_id, channel, note_range, event_filter, transpose);
    if report.error.is_some()
        && let Some(old) = previous
    {
        let _ = connect_midi(
            old.port,
            plugin_id,
            old.channel,
            old.note_range,
            old.event_filter,
            old.transpose,
        );
    }
    report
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
        assert_eq!(
            report.error.as_ref().map(|e| e.to_string()).as_deref(),
            Some("plugin 9999 not found")
        );
        assert!(report.warning.is_none());
        assert!(report.lines.is_empty());
    }
}

/// One virtual bus and the real device it is bound to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiBindingView {
    pub bus: String,
    pub device: Option<String>,
}

/// Bind a virtual bus to a real MIDI input device.
pub fn bind_midi_bus(bus: &str, device: &str) -> AppResult<()> {
    midi_router().bind(bus, device).map_err(AppError::invalid)
}

/// Real MIDI input ports visible to the current backend.
pub fn midi_input_ports() -> AppResult<Vec<String>> {
    Ok(spaph_midi::list_input_ports()?)
}

/// Unbind a virtual bus from its real input device. Returns whether it was bound.
pub fn unbind_midi_bus(bus: &str) -> bool {
    midi_router().unbind(bus)
}

/// Current virtual-bus bindings, in bus order.
pub fn midi_bindings() -> Vec<MidiBindingView> {
    let router = midi_router();
    (1..=router.bus_count())
        .map(|i| {
            let bus = format!("midi{}", i);
            let device = router.binding(&bus);
            MidiBindingView { bus, device }
        })
        .collect()
}

/// Saved bus bindings, used when a rig script must be rolled back.
#[derive(Clone, Debug, Default)]
pub struct MidiSnapshot(Vec<(String, Option<String>)>);

/// Capture the current bus bindings.
pub fn snapshot_bindings() -> MidiSnapshot {
    MidiSnapshot(
        midi_bindings()
            .into_iter()
            .map(|b| (b.bus, b.device))
            .collect(),
    )
}

/// Restore bus bindings. Returns one message per binding that could not be restored.
pub fn restore_bindings(snapshot: &MidiSnapshot) -> Vec<String> {
    let router = midi_router();
    let mut errors = Vec::new();
    for (bus, wanted) in &snapshot.0 {
        if router.binding(bus) == *wanted {
            continue;
        }
        match wanted {
            Some(device) => {
                if let Err(e) = router.bind(bus, device) {
                    errors.push(format!("midi {}: {}", bus, e));
                }
            }
            None => {
                router.unbind(bus);
            }
        }
    }
    errors
}
