use super::views::*;
use super::*;

pub(super) async fn list_plugin_midi(Path(id): Path<u32>) -> impl IntoResponse {
    match spaph_app::plugin_view(id) {
        Some(view) => ok(json!(
            view.midi_connections
                .iter()
                .map(midi_route_json)
                .collect::<Vec<_>>()
        )),
        None => not_found(format!("no plugin with id {}", id)),
    }
}

pub(super) fn parse_event_filter(
    value: Option<&str>,
) -> Result<spaph_types::MidiEventFilter, String> {
    match value.unwrap_or("all").to_ascii_lowercase().as_str() {
        "all" => Ok(spaph_types::MidiEventFilter::All),
        "notes" | "nocc" => Ok(spaph_types::MidiEventFilter::NotesOnly),
        "cc" => Ok(spaph_types::MidiEventFilter::CcOnly),
        other => Err(format!("unknown event filter '{}' (all, notes, cc)", other)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MidiRouteReq {
    channel: Option<u8>,
    note_min: Option<u8>,
    note_max: Option<u8>,
    event_filter: Option<String>,
    transpose: Option<i8>,
}

pub(super) async fn put_plugin_midi(
    Path((id, bus)): Path<(u32, String)>,
    Json(req): Json<MidiRouteReq>,
) -> Response {
    let note_range = match (req.note_min, req.note_max) {
        (None, None) => None,
        (Some(a), Some(b)) if a <= b && b <= 127 => Some((a, b)),
        _ => {
            return bad_request("note_min and note_max must both be 0..=127 with min <= max")
                .into_response();
        }
    };
    if let Some(ch) = req.channel
        && !(1..=16).contains(&ch)
    {
        return bad_request("channel must be 1..=16").into_response();
    }
    let event_filter = match parse_event_filter(req.event_filter.as_deref()) {
        Ok(f) => f,
        Err(e) => return bad_request(e).into_response(),
    };
    let channel = req.channel;
    let transpose = req.transpose;
    match on_console(move || {
        let report =
            spaph_app::replace_midi_route(bus, id, channel, note_range, event_filter, transpose);
        if let Some(error) = report.error {
            return Err(error);
        }
        Ok((status_json(), report.warning))
    })
    .await
    {
        Ok((status, warning)) => {
            events::status_changed(status.clone());
            ok(json!({ "status": status, "warning": warning })).into_response()
        }
        Err(e) => app_error(e).into_response(),
    }
}

#[derive(Deserialize)]
pub(super) struct MidiRouteQuery {
    channel: Option<u8>,
}

pub(super) async fn delete_plugin_midi(
    Path((id, bus)): Path<(u32, String)>,
    Query(query): Query<MidiRouteQuery>,
) -> Response {
    if let Some(ch) = query.channel
        && !(1..=16).contains(&ch)
    {
        return bad_request("channel must be 1..=16").into_response();
    }
    let channel = query.channel;
    match on_console(move || spaph_app::disconnect_midi_route(&bus, id, channel)).await {
        Ok(()) => ok_status(status_json()).into_response(),
        Err(e) => app_error(e).into_response(),
    }
}
