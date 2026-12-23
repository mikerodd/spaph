//! Console-thread implementation of the web adapter's host port.

use spaph_app::{AppError, AppResult, EditorAction, ScriptInfo, SessionEntry};
use spaph_web::{ConsoleJob, WebConsole};

pub(crate) struct ConsoleWebHost;

/// Start the web adapter with this process's console host.
pub(crate) fn spawn_web(port: u16) {
    spaph_web::spawn(port, std::sync::Arc::new(ConsoleWebHost));
}

impl WebConsole for ConsoleWebHost {
    fn run(&self, job: ConsoleJob) -> Result<(), String> {
        crate::console::run_on_console_thread(job)
    }

    fn close_editor(&self, id: u32) {
        let _ =
            crate::console::run_on_console_thread(move || crate::console::close_editor_window(id));
    }

    fn apply_editor(&self, action: EditorAction) {
        let _ = crate::console::run_on_console_thread(move || {
            crate::plugin::apply_editor_action(action)
        });
    }

    fn pump_editors(&self) {
        let _ = crate::console::run_on_console_thread(crate::console::pump_editors);
    }

    fn load_session(&self, entry: SessionEntry) -> AppResult<()> {
        crate::console::run_on_console_thread(move || crate::session::load_session_entry(&entry))
            .map_err(AppError::internal)?
    }

    fn apply_rig(&self, rig: ScriptInfo) -> AppResult<()> {
        crate::console::run_on_console_thread(move || crate::rig::apply_rig(&rig))
            .map_err(AppError::internal)?
            .map_err(AppError::invalid)
    }
}
