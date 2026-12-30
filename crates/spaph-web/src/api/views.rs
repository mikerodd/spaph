use super::*;

pub(super) fn midi_route_json(c: &spaph_app::MidiRouteView) -> Value {
    json!({
        "bus": c.port,
        "device": c.device,
        "channel": c.channel,
        "note_min": c.note_range.map(|r| r.0),
        "note_max": c.note_range.map(|r| r.1),
        "transpose": c.transpose,
        "event_filter": c.event_filter,
    })
}

pub(super) fn plugin_json(p: &spaph_app::PluginView) -> Value {
    let midi = p
        .midi_connections
        .iter()
        .map(midi_route_json)
        .collect::<Vec<_>>();
    json!({
        "id": p.id,
        "plugin_id": p.plugin_id,
        "name": p.name,
        "alias": p.alias,
        "format": p.format,
        "gain": p.gain,
        "input_from": p.input_from,
        "audio_armed": p.audio_armed,
        "audio_output": p.audio_output,
        "midi_connections": midi,
    })
}

/// Current level-meter readings, keyed by plugin id, plus the backing track under "backing".
pub(super) fn meters_json() -> Value {
    let mut out = serde_json::Map::new();
    for m in spaph_app::meter_snapshot() {
        out.insert(
            m.id.to_string(),
            json!({ "rms": m.rms, "peak": m.peak, "clip": m.clip }),
        );
    }
    let b = spaph_app::backing_meter();
    out.insert(
        "backing".to_string(),
        json!({ "rms": b.rms, "peak": b.peak, "clip": b.clip }),
    );
    Value::Object(out)
}

pub(super) fn backing_view_json(v: &spaph_app::BackingStatusView) -> Value {
    json!({
        "file": v.file,
        "state": v.state,
        "position_secs": v.position_secs,
        "duration_secs": v.duration_secs,
        "volume_db": v.volume_db,
        "dir_configured": v.dir_configured,
    })
}

pub(super) fn backing_json() -> Value {
    backing_view_json(&spaph_app::backing_status())
}

pub(super) fn transport_view_json(v: &spaph_app::TransportStatusView) -> Value {
    json!({
        "state": v.state,
        "bpm": v.bpm,
        "time_signature_numerator": v.time_signature_numerator,
        "time_signature_denominator": v.time_signature_denominator,
        "position_beats": v.position_beats,
        "position_samples": v.position_samples,
    })
}

pub(super) fn transport_json() -> Value {
    transport_view_json(&spaph_app::transport_status())
}

/// Push meter readings over the event WebSocket while a client is listening.
/// Backing-track snapshots ride the same tick: a few times a second while
/// playing (for the position display) and once when playback ends.
pub(super) fn preset_json(p: &spaph_app::PresetEntry) -> Value {
    json!({ "id": p.id, "name": p.name })
}

pub(super) fn script_json(script: &spaph_app::ScriptInfo) -> Value {
    json!({
        "id": script.id,
        "name": script.name,
        "description": script.description,
        "kind": script.kind.as_str(),
        "params": script.params.iter().map(|p| json!({
            "name": p.name,
            "default": p.default,
        })).collect::<Vec<_>>(),
        "error": script.error,
    })
}

pub(super) fn entry_json(entry: &spaph_app::SceneEntry) -> Value {
    json!({
        "name": entry.display_name(),
        "notes": entry.notes,
        "status": entry.status,
        "session_id": entry.session.as_ref().map(|s| s.id.clone()),
        "session_exists": entry.session.as_ref().map(|s| s.exists),
        "play_along": entry.play_along.iter().map(|f| json!({
            "file": f,
            "exists": spaph_app::backing_track_exists(f),
        })).collect::<Vec<_>>(),
        "sheet": entry.sheet.is_some(),
        "sheet_exists": entry.sheet.as_ref().map(|s| s.exists),
        "error": entry.error,
    })
}

pub(super) fn scene_json(scene: &spaph_app::SceneInfo) -> Value {
    json!({
        "id": scene.id,
        "name": scene.name,
        "description": scene.description,
        "entries": scene.entries.iter().map(entry_json).collect::<Vec<_>>(),
        "error": scene.error,
    })
}

pub(super) fn session_entry_json(session: &spaph_app::SessionEntry) -> Value {
    json!({
        "id": session.id,
        "name": session.name,
        "exists": session.exists,
        "scenes": session.scenes,
        "loadable": session.loadable,
        "reason": session.reason,
    })
}

/// Whether a supervising launcher started this process (`SPAPH_SUPERVISED=1`,
/// set by `start.sh`/`start.bat`). Only then can a restart exit code relaunch
/// spaph; a directly launched instance would just stay down.
pub(super) fn supervised() -> bool {
    use std::sync::OnceLock;
    static SUPERVISED: OnceLock<bool> = OnceLock::new();
    *SUPERVISED.get_or_init(|| {
        std::env::var_os("SPAPH_SUPERVISED").is_some_and(|v| !v.is_empty() && v != "0")
    })
}

pub(super) fn status_json() -> Value {
    let perf = spaph_app::performance();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "supervised": supervised(),
        "rig": perf.rig().as_ref().map(script_json),
        "scene": perf.scene().as_ref().map(scene_json),
        "session": perf.session().as_ref().map(session_entry_json),
        "audio_output": spaph_app::audio_output_name(),
        "midi_bindings": spaph_app::midi_bindings().iter().map(|b| json!({
            "bus": b.bus,
            "device": b.device,
        })).collect::<Vec<_>>(),
    })
}
