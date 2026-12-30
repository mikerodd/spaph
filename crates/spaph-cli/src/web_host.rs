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

    fn show_editor(&self, id: u32, open: bool) -> Result<(), String> {
        crate::console::run_on_console_thread(move || {
            if open {
                crate::console::open_editor_window(id)?;
                // Service once immediately so the window paints without
                // waiting for the next console-loop tick.
                crate::console::pump_editors();
            } else {
                crate::console::close_editor_window(id);
            }
            Ok(())
        })?
    }

    fn pump_editors(&self) {
        let _ = crate::console::run_on_console_thread(crate::console::pump_editors);
    }

    fn load_session(&self, entry: SessionEntry) -> AppResult<()> {
        crate::console::run_on_console_thread(move || crate::session::load_session_entry(&entry))
            .map_err(AppError::internal)?
    }

    fn request_restart(&self) -> Result<(), String> {
        crate::console::run_on_console_thread(move || {
            crate::state::runtime().request_restart();
        })
    }

    fn apply_rig(&self, rig: ScriptInfo) -> AppResult<()> {
        crate::console::run_on_console_thread(move || crate::rig::apply_rig(&rig))
            .map_err(AppError::internal)?
            .map_err(AppError::invalid)
    }
}
