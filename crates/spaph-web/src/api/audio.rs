use super::views::*;
use super::*;

pub(super) async fn arm_audio(Path(id): Path<u32>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::connect_plugin_to_audio(id)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

pub(super) async fn disarm_audio(Path(id): Path<u32>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::disconnect_plugin_from_audio(id)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AudioLinkReq {
    source: u32,
    target: u32,
}

pub(super) async fn connect_audio_link(Json(req): Json<AudioLinkReq>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::connect_plugins(req.source, req.target)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

pub(super) async fn disconnect_audio_link(Path(target): Path<u32>) -> impl IntoResponse {
    match on_console(move || {
        spaph_app::disconnect_plugin(target)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

// ---- MIDI routing ----------------------------------------------------------
