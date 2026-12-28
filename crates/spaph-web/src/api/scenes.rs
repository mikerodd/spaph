use super::views::*;
use super::*;

#[derive(Deserialize, Default)]
pub(super) struct ScriptsQuery {
    kind: Option<String>,
}

pub(super) async fn list_kinds() -> impl IntoResponse {
    let scripts = spaph_app::script_catalog();
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for script in &scripts {
        *counts.entry(script.kind.as_str().to_string()).or_default() += 1;
    }
    let rank = |kind: &str| match kind {
        "rig" => 0,
        "session" => 1,
        "startup" => 2,
        "generic" => 3,
        "invalid" => 5,
        _ => 4,
    };
    let mut kinds: Vec<(String, usize)> = counts.into_iter().collect();
    kinds.sort_by_key(|(kind, _)| (rank(kind), kind.clone()));
    let out: Vec<Value> = kinds
        .into_iter()
        .map(|(id, count)| {
            json!({
                "id": id,
                "label": spaph_app::kind_label(&id),
                "count": count,
            })
        })
        .collect();
    ok(json!(out))
}

pub(super) async fn list_scripts(Query(query): Query<ScriptsQuery>) -> impl IntoResponse {
    let scripts = spaph_app::script_catalog();
    let filtered: Vec<&spaph_app::ScriptInfo> = match query.kind.as_deref() {
        Some(kind) => scripts
            .iter()
            .filter(|s| s.kind.as_str().eq_ignore_ascii_case(kind))
            .collect(),
        None => scripts.iter().collect(),
    };
    ok(json!(
        filtered.iter().map(|s| script_json(s)).collect::<Vec<_>>()
    ))
}

pub(super) async fn list_scenes() -> impl IntoResponse {
    let scenes = spaph_app::scene_catalog();
    ok(json!(scenes.iter().map(scene_json).collect::<Vec<_>>()))
}

pub(super) async fn get_scene(Path(id): Path<String>) -> impl IntoResponse {
    match spaph_app::scene_by_id(&id) {
        Some(scene) => ok(scene_json(&scene)),
        None => not_found(format!("unknown scene id: {}", id)),
    }
}

pub(super) async fn start_scene(Path(id): Path<String>) -> impl IntoResponse {
    let Some(scene) = spaph_app::scene_by_id(&id) else {
        return not_found(format!("unknown scene id: {}", id));
    };
    if let Some(error) = scene.error.clone() {
        return bad_request(error);
    }
    match on_console(move || {
        spaph_app::scene_start(&scene.path, |plugin_id| {
            crate::console().close_editor(plugin_id);
        })?;
        Ok(status_json())
    })
    .await
    {
        // Scene transitions unload the backing track server-side; push the
        // fresh backing status so clients don't keep believing a stale
        // file is loaded (their autoplay shortcut would skip the reload).
        Ok(status) => {
            events::backing_changed(backing_json());
            ok_status(status)
        }
        Err(e) => app_error(e),
    }
}

pub(super) async fn end_scene() -> impl IntoResponse {
    match on_console(|| {
        spaph_app::scene_end(|plugin_id| {
            crate::console().close_editor(plugin_id);
        });
        Ok(status_json())
    })
    .await
    {
        Ok(status) => {
            events::backing_changed(backing_json());
            ok_status(status)
        }
        Err(e) => app_error(e),
    }
}

/// Gig-view tap on a setlist entry: load its session (if any) on the console
/// thread, then render its sheet (if any). A failed session load is reported
/// in the body but never blocks the sheet, mirroring live-session's tap.
pub(super) async fn open_scene_entry(
    Path((scene_id, idx)): Path<(String, usize)>,
) -> impl IntoResponse {
    let Some(scene) = spaph_app::scene_by_id(&scene_id) else {
        return not_found(format!("unknown scene id: {scene_id}"));
    };
    let Some(entry) = scene.entries.get(idx) else {
        return not_found(format!("scene {scene_id} has no entry {idx}"));
    };
    let mut session_error: Option<String> = None;
    if let Some(session) = &entry.session {
        if session.exists {
            match spaph_app::session_by_id(&session.id) {
                Some(session_entry) => {
                    match on_console(move || {
                        crate::console().load_session(session_entry)?;
                        Ok(())
                    })
                    .await
                    {
                        Ok(()) => {
                            events::status_changed(status_json());
                            // The session load unloaded any previous
                            // playalong; tell clients before they decide
                            // whether the new entry's track needs loading.
                            events::backing_changed(backing_json());
                        }
                        Err(e) => session_error = Some(e.to_string()),
                    }
                }
                None => session_error = Some("session not found in catalog".to_string()),
            }
        } else {
            session_error = Some("session file not found".to_string());
        }
    }
    let (mut sheet, mut sheet_error) = (None::<Value>, None::<String>);
    if let Some(sheet_ref) = &entry.sheet {
        if sheet_ref.exists {
            match crate::gig::render_sheet(&sheet_ref.path) {
                Ok(rendered) => {
                    sheet = Some(json!({
                        "html": rendered.html,
                        "warnings": rendered.warnings,
                    }));
                }
                Err(e) => sheet_error = Some(e),
            }
        } else {
            sheet_error = Some("sheet file not found".to_string());
        }
    }
    ok(json!({
        "status": status_json(),
        "entry": entry_json(entry),
        "session_error": session_error,
        "sheet": sheet,
        "sheet_error": sheet_error,
    }))
}

pub(super) async fn get_status() -> impl IntoResponse {
    ok(status_json())
}
