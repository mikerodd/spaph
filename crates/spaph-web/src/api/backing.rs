use super::views::*;
use super::*;

#[derive(Deserialize)]
pub(super) struct BackingLoadReq {
    file: String,
}

#[derive(Deserialize)]
pub(super) struct BackingSeekReq {
    position_secs: Option<f64>,
    delta_secs: Option<f64>,
}

#[derive(Deserialize)]
pub(super) struct BackingGainReq {
    db: f32,
}

pub(super) async fn run_backing_op<F>(f: F) -> Result<Value, spaph_app::AppError>
where
    F: FnOnce() -> spaph_app::AppResult<spaph_app::BackingStatusView> + Send + 'static,
{
    let view = on_console(f).await?;
    let data = backing_view_json(&view);
    events::backing_changed(data.clone());
    Ok(data)
}

pub(super) fn backing_result(r: Result<Value, spaph_app::AppError>) -> impl IntoResponse {
    match r {
        Ok(data) => ok_status(data),
        Err(e) => app_error(e),
    }
}

pub(super) async fn get_backing() -> impl IntoResponse {
    ok(backing_json())
}

pub(super) async fn list_backing_tracks() -> impl IntoResponse {
    let tracks = on_console(|| Ok::<_, spaph_app::AppError>(spaph_app::backing_tracks()))
        .await
        .unwrap_or_default();
    ok(json!(
        tracks
            .iter()
            .map(|t| json!({ "file": t.file, "duration_secs": t.duration_secs }))
            .collect::<Vec<_>>()
    ))
}

pub(super) async fn post_backing_load(Json(req): Json<BackingLoadReq>) -> impl IntoResponse {
    backing_result(run_backing_op(move || spaph_app::backing_load(&req.file)).await).into_response()
}

pub(super) async fn post_backing_play() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_play).await).into_response()
}

pub(super) async fn post_backing_pause() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_pause).await).into_response()
}

pub(super) async fn post_backing_stop() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_stop).await).into_response()
}

pub(super) async fn post_backing_begin() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_begin).await).into_response()
}

pub(super) async fn post_backing_unload() -> impl IntoResponse {
    backing_result(run_backing_op(spaph_app::backing_unload).await).into_response()
}

pub(super) async fn post_backing_seek(Json(req): Json<BackingSeekReq>) -> impl IntoResponse {
    let result = if let Some(pos) = req.position_secs {
        run_backing_op(move || spaph_app::backing_seek_to(pos)).await
    } else if let Some(delta) = req.delta_secs {
        run_backing_op(move || spaph_app::backing_seek_relative(delta)).await
    } else {
        Err(spaph_app::AppError::invalid(
            "seek needs position_secs or delta_secs",
        ))
    };
    backing_result(result).into_response()
}

pub(super) async fn post_backing_gain(Json(req): Json<BackingGainReq>) -> impl IntoResponse {
    backing_result(run_backing_op(move || spaph_app::backing_set_gain(req.db)).await)
        .into_response()
}
