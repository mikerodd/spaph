//! Typed web event emitters.
//!
//! Every WebSocket event is produced here so payload names and shapes cannot
//! drift between handlers.

use serde_json::{Value, json};
use std::sync::OnceLock;
use tokio::sync::broadcast;

fn events() -> &'static broadcast::Sender<Value> {
    static TX: OnceLock<broadcast::Sender<Value>> = OnceLock::new();
    TX.get_or_init(|| broadcast::channel(256).0)
}

/// The process event bus, shared with the WebSocket handler.
pub(super) fn sender() -> broadcast::Sender<Value> {
    events().clone()
}

/// Whether at least one WebSocket client is subscribed.
pub(super) fn has_listeners() -> bool {
    events().receiver_count() > 0
}

fn message(kind: &str, data: Value) -> Value {
    json!({"type": kind, "data": data})
}

fn emit(kind: &str, data: Value) {
    let _ = events().send(message(kind, data));
}

pub(super) fn plugin_loaded(plugin: &Value) {
    emit("plugin.loaded", plugin.clone());
}

pub(super) fn plugin_changed(plugin: Value) {
    emit("plugin.changed", plugin);
}

pub(super) fn plugin_unloaded(id: u32) {
    emit("plugin.unloaded", json!({"id": id}));
}

pub(super) fn defaults_changed(defaults: Value) {
    emit("defaults.changed", defaults);
}

pub(super) fn status_changed(status: Value) {
    emit("status.changed", status);
}

pub(super) fn meters(readings: Value) {
    emit("meters", readings);
}

pub(super) fn backing_changed(status: Value) {
    emit("backing.changed", status);
}

pub(super) fn transport_changed(status: Value) {
    emit("transport.changed", status);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_use_the_type_data_envelope() {
        assert_eq!(
            message("plugin.unloaded", json!({"id": 3})),
            json!({"type": "plugin.unloaded", "data": {"id": 3}})
        );
        assert_eq!(
            message("meters", json!({"1": {"rms": 0.1}})),
            json!({"type": "meters", "data": {"1": {"rms": 0.1}}})
        );
    }
}
