use super::views::*;
use super::*;

pub(super) async fn midi_inputs() -> impl IntoResponse {
    match spaph_app::midi_input_ports() {
        Ok(ports) => ok(json!(ports)),
        Err(e) => app_error(e),
    }
}

pub(super) async fn audio_outputs() -> impl IntoResponse {
    match spaph_app::audio_outputs() {
        Ok(devices) => ok(json!(devices)),
        Err(e) => app_error(e),
    }
}

/// Compiled-in audio backends plus the startup-only stream settings.
pub(super) async fn audio_backends() -> impl IntoResponse {
    let settings = spaph_app::audio_settings();
    let backends: Vec<Value> = settings
        .backends
        .into_iter()
        .map(|b| json!({"name": b.name, "available": b.available, "in_use": b.in_use}))
        .collect();
    ok(json!({
        "backends": backends,
        "sample_rate": settings.sample_rate,
        "buffer_size": settings.buffer_size,
        "output": settings.output,
    }))
}

pub(super) async fn list_midi_bindings() -> impl IntoResponse {
    let bindings: Vec<Value> = spaph_app::midi_bindings()
        .into_iter()
        .map(|b| json!({"bus": b.bus, "device": b.device}))
        .collect();
    ok(json!(bindings))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MidiBindReq {
    device: String,
}

pub(super) async fn bind_midi(
    Path(bus): Path<String>,
    Json(req): Json<MidiBindReq>,
) -> impl IntoResponse {
    console_status_response(on_console(move || spaph_app::bind_midi_bus(&bus, &req.device)).await)
}

pub(super) async fn unbind_midi(Path(bus): Path<String>) -> impl IntoResponse {
    console_status_response(
        on_console(move || {
            spaph_app::unbind_midi_bus(&bus);
            Ok(())
        })
        .await,
    )
}

pub(super) async fn get_defaults() -> impl IntoResponse {
    let d = spaph_app::defaults();
    ok(json!({ "audio_output": d.audio_output }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DefaultsReq {
    audio_output: Option<String>,
}

pub(super) async fn put_defaults(Json(req): Json<DefaultsReq>) -> impl IntoResponse {
    // Apply an audio-output change at runtime: resolve the device name to an index and switch
    // the stream (set_output_device restarts it). The live index is owned by spaph_audio, so
    // future `audio connect <id>` calls use the new default.
    let old_audio = spaph_app::defaults().audio_output;
    if req.audio_output != old_audio
        && let Err(e) = spaph_app::set_audio_output(req.audio_output.as_deref())
    {
        return app_error(e);
    }
    // Only audio_output may be changed via API.
    let data = match spaph_app::set_defaults(req.audio_output) {
        Ok(d) => json!({ "audio_output": d.audio_output }),
        Err(e) => return app_error(e),
    };
    events::defaults_changed(data.clone());
    events::status_changed(status_json());
    ok(data)
}
