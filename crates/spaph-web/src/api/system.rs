//! System-level actions: restarting the spaph process.

use super::views::supervised;
use super::{conflict, internal};
use axum::{Json, http::StatusCode};
use serde_json::{Value, json};

/// `POST /system/restart`: ask the console thread to shut spaph down with the
/// restart exit code (75), so a supervising launcher (`start.sh`/`start.bat`,
/// or a service manager configured the same way) relaunches it. Without a
/// supervisor there is nothing to relaunch spaph, so refuse — the button would
/// otherwise just shut the process down mid-session.
pub(super) async fn post_system_restart() -> (StatusCode, Json<Value>) {
    if !supervised() {
        return conflict(
            "restart unavailable: spaph was not started under a supervisor (start.sh/start.bat)",
        );
    }
    // request_restart blocks until the console thread runs the job; keep that
    // off the async worker (same pattern as on_console_typed).
    let console = crate::console();
    match tokio::task::spawn_blocking(move || console.request_restart()).await {
        Ok(Ok(())) => (
            StatusCode::ACCEPTED,
            Json(json!({"ok": true, "data": {"restarting": true}})),
        ),
        Ok(Err(e)) => internal(e),
        Err(e) => internal(format!("console task failed: {}", e)),
    }
}
