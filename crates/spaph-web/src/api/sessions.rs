use super::views::*;
use super::*;

pub(super) async fn list_sessions() -> impl IntoResponse {
    ok(json!(
        spaph_app::session_catalog()
            .iter()
            .map(session_entry_json)
            .collect::<Vec<_>>()
    ))
}

pub(super) async fn load_session(Path(id): Path<String>) -> impl IntoResponse {
    let Some(entry) = spaph_app::session_by_id(&id) else {
        return not_found(format!("unknown session id: {}", id));
    };
    match on_console(move || {
        crate::console().load_session(entry)?;
        Ok(status_json())
    })
    .await
    {
        // Loading a session unloads the previous playalong server-side.
        Ok(status) => {
            events::backing_changed(backing_json());
            ok_status(status)
        }
        Err(e) => app_error(e),
    }
}

pub(super) async fn apply_rig(Path(id): Path<String>) -> impl IntoResponse {
    let Some(rig) = spaph_app::script_catalog()
        .into_iter()
        .find(|s| s.id == id && s.kind.as_str() == "rig")
    else {
        return not_found(format!("unknown rig id: {}", id));
    };
    match on_console(move || {
        crate::console().apply_rig(rig)?;
        Ok(status_json())
    })
    .await
    {
        Ok(status) => ok_status(status),
        Err(e) => app_error(e),
    }
}

pub(super) async fn delete_rig(Path(id): Path<String>) -> impl IntoResponse {
    match spaph_app::delete_rig(&id) {
        Ok(_) => ok(json!({ "deleted": true, "id": id })),
        Err(e) => app_error(e),
    }
}

pub(super) async fn list_rigs() -> impl IntoResponse {
    ok(json!(
        spaph_app::rig_catalog()
            .iter()
            .map(script_json)
            .collect::<Vec<_>>()
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveRigReq {
    name: String,
}

pub(super) async fn save_rig(Json(req): Json<SaveRigReq>) -> impl IntoResponse {
    match spaph_app::save_rig(&req.name) {
        Ok(path) => {
            let saved = spaph_app::rig_catalog()
                .into_iter()
                .find(|r| r.path == path);
            match saved {
                Some(rig) => ok(json!({ "rig": script_json(&rig) })),
                None => ok(json!({ "saved": true })),
            }
        }
        Err(e) => app_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveSessionReq {
    name: String,
    #[serde(default)]
    overwrite: bool,
}

pub(super) async fn save_session(Json(req): Json<SaveSessionReq>) -> impl IntoResponse {
    if let Err(e) = spaph_app::validate_session_name(std::path::Path::new(&req.name)) {
        return bad_request(e.to_string());
    }
    let path = std::path::PathBuf::from(&req.name);
    let overwrite = req.overwrite;
    match on_console(move || spaph_app::save_session(&path, overwrite)).await {
        Ok(report) => ok(json!({
            "saved": report.saved.to_string_lossy(),
            "zip": report.zip,
            "warnings": report.warnings,
        })),
        Err(e) => app_error(e),
    }
}
