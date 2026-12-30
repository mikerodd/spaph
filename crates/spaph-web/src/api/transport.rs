use super::views::*;
use super::*;

pub(super) async fn run_transport_op<F>(f: F) -> Result<Value, spaph_app::AppError>
where
    F: FnOnce() -> spaph_app::AppResult<spaph_app::TransportStatusView> + Send + 'static,
{
    let view = on_console(f).await?;
    let data = transport_view_json(&view);
    events::transport_changed(data.clone());
    Ok(data)
}

pub(super) fn transport_result(r: Result<Value, spaph_app::AppError>) -> impl IntoResponse {
    match r {
        Ok(data) => ok(data),
        Err(e) => app_error(e),
    }
}

pub(super) async fn get_transport() -> impl IntoResponse {
    ok(transport_json())
}

pub(super) async fn post_transport_play() -> impl IntoResponse {
    transport_result(run_transport_op(spaph_app::transport_play).await).into_response()
}

pub(super) async fn post_transport_pause() -> impl IntoResponse {
    transport_result(run_transport_op(spaph_app::transport_pause).await).into_response()
}

pub(super) async fn post_transport_stop() -> impl IntoResponse {
    transport_result(run_transport_op(spaph_app::transport_stop).await).into_response()
}

#[derive(Deserialize)]
pub(super) struct TransportBpmReq {
    bpm: f64,
}

#[derive(Deserialize)]
pub(super) struct TransportTimeReq {
    numerator: i32,
    denominator: i32,
}

pub(super) async fn post_transport_bpm(Json(req): Json<TransportBpmReq>) -> impl IntoResponse {
    transport_result(run_transport_op(move || spaph_app::transport_set_bpm(req.bpm)).await)
        .into_response()
}

pub(super) async fn post_transport_time(Json(req): Json<TransportTimeReq>) -> impl IntoResponse {
    transport_result(
        run_transport_op(move || {
            spaph_app::transport_set_time_signature(req.numerator, req.denominator)
        })
        .await,
    )
    .into_response()
}
