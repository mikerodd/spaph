//! Process-wide service state used by the CLI front-ends.
//!
//! Each service owns its own fields behind a single `OnceLock`, so the command layer
//! accesses state through methods instead of loose module-level statics.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::{JoinHandle, ThreadId};

/// Interface/runtime services for the CLI front-ends.
pub(crate) struct Services {
    execution: ExecutionState,
    runtime: RuntimeState,
}

static SERVICES: OnceLock<Services> = OnceLock::new();

pub(crate) fn services() -> &'static Services {
    SERVICES.get_or_init(|| Services {
        execution: ExecutionState::new(),
        runtime: RuntimeState::new(),
    })
}

pub(crate) use spaph_app::{app, manager, scene};

pub(crate) fn execution() -> &'static ExecutionState {
    &services().execution
}

pub(crate) fn runtime() -> &'static RuntimeState {
    &services().runtime
}

/// Script/OSC execution flags and the nested-script directory stack.
pub(crate) struct ExecutionState {
    in_script: AtomicBool,
    in_osc: AtomicBool,
    cmd_error: AtomicBool,
    load_depth: AtomicU32,
    script_dir_stack: Mutex<Vec<PathBuf>>,
}

impl ExecutionState {
    fn new() -> Self {
        Self {
            in_script: AtomicBool::new(false),
            in_osc: AtomicBool::new(false),
            cmd_error: AtomicBool::new(false),
            load_depth: AtomicU32::new(0),
            script_dir_stack: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn in_script(&self) -> bool {
        self.in_script.load(Ordering::Relaxed)
    }

    pub(crate) fn set_in_script(&self, value: bool) -> bool {
        self.in_script.swap(value, Ordering::Relaxed)
    }

    pub(crate) fn in_osc(&self) -> bool {
        self.in_osc.load(Ordering::Relaxed)
    }

    pub(crate) fn set_in_osc(&self, value: bool) {
        self.in_osc.store(value, Ordering::Relaxed);
    }

    pub(crate) fn cmd_error(&self) -> bool {
        self.cmd_error.load(Ordering::Relaxed)
    }

    pub(crate) fn set_cmd_error(&self, value: bool) {
        self.cmd_error.store(value, Ordering::Relaxed);
    }

    pub(crate) fn load_depth(&self) -> u32 {
        self.load_depth.load(Ordering::Relaxed)
    }

    pub(crate) fn enter_load(&self) {
        self.load_depth.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn leave_load(&self) {
        self.load_depth.fetch_sub(1, Ordering::Relaxed);
    }

    pub(crate) fn push_script_dir(&self, dir: Option<PathBuf>) -> bool {
        if let Some(d) = dir {
            self.script_dir_stack.lock().unwrap().push(d);
            true
        } else {
            false
        }
    }

    pub(crate) fn pop_script_dir(&self, pushed: bool) {
        if pushed {
            self.script_dir_stack.lock().unwrap().pop();
        }
    }

    pub(crate) fn current_script_dir(&self) -> Option<PathBuf> {
        self.script_dir_stack.lock().unwrap().last().cloned()
    }
}

/// An open editor window. Only ever touched on the console thread.
pub(crate) struct OpenEditor(pub(crate) Box<dyn spaph_plugin::EditorSession>);

// SAFETY: sessions are created, ticked and closed only on the console thread (enforced by
// `open_editor_window`); the mutex is only needed to reach the registry through a service.
unsafe impl Send for OpenEditor {}

#[cfg(feature = "web")]
pub(crate) type ConsoleJob = Box<dyn FnOnce() + Send + 'static>;

#[cfg(feature = "web")]
struct ConsoleJobs {
    tx: std::sync::mpsc::Sender<ConsoleJob>,
    rx: Mutex<Option<std::sync::mpsc::Receiver<ConsoleJob>>>,
}

/// Runtime service state for the OSC server, prompt reader, terminal, console thread,
/// open editor windows, and web-to-console job queue.
pub(crate) struct RuntimeState {
    osc_stop: OnceLock<Arc<AtomicBool>>,
    osc_thread: Mutex<Option<JoinHandle<()>>>,
    stdin_stop: OnceLock<Arc<AtomicBool>>,
    stdin_thread: Mutex<Option<JoinHandle<()>>>,
    console_thread: OnceLock<ThreadId>,
    #[cfg(unix)]
    saved_term: OnceLock<libc::termios>,
    #[cfg(windows)]
    saved_console_mode: OnceLock<u32>,
    editors: Mutex<HashMap<u32, OpenEditor>>,
    /// Set by the web restart endpoint (on the console thread); the console
    /// loop then ends the shell like `quit`, and `run_main` exits with
    /// `RESTART_EXIT_CODE` so a supervising launcher relaunches spaph.
    restart_requested: AtomicBool,
    #[cfg(feature = "web")]
    console_jobs: ConsoleJobs,
}

impl RuntimeState {
    fn new() -> Self {
        #[cfg(feature = "web")]
        let console_jobs = {
            let (tx, rx) = std::sync::mpsc::channel();
            ConsoleJobs {
                tx,
                rx: Mutex::new(Some(rx)),
            }
        };
        Self {
            osc_stop: OnceLock::new(),
            osc_thread: Mutex::new(None),
            stdin_stop: OnceLock::new(),
            stdin_thread: Mutex::new(None),
            console_thread: OnceLock::new(),
            #[cfg(unix)]
            saved_term: OnceLock::new(),
            #[cfg(windows)]
            saved_console_mode: OnceLock::new(),
            editors: Mutex::new(HashMap::new()),
            restart_requested: AtomicBool::new(false),
            #[cfg(feature = "web")]
            console_jobs,
        }
    }

    pub(crate) fn osc_stop(&self) -> Arc<AtomicBool> {
        self.osc_stop
            .get_or_init(|| Arc::new(AtomicBool::new(false)))
            .clone()
    }

    pub(crate) fn osc_thread(&self) -> MutexGuard<'_, Option<JoinHandle<()>>> {
        self.osc_thread.lock().unwrap()
    }

    pub(crate) fn stdin_stop(&self) -> Arc<AtomicBool> {
        self.stdin_stop
            .get_or_init(|| Arc::new(AtomicBool::new(false)))
            .clone()
    }

    pub(crate) fn stdin_thread(&self) -> MutexGuard<'_, Option<JoinHandle<()>>> {
        self.stdin_thread.lock().unwrap()
    }

    pub(crate) fn set_console_thread(&self, id: ThreadId) {
        let _ = self.console_thread.set(id);
    }

    pub(crate) fn on_console_thread(&self) -> bool {
        self.console_thread
            .get()
            .is_some_and(|id| *id == std::thread::current().id())
    }

    pub(crate) fn editors(&self) -> MutexGuard<'_, HashMap<u32, OpenEditor>> {
        self.editors.lock().unwrap()
    }

    #[cfg(unix)]
    pub(crate) fn set_saved_term(&self, term: libc::termios) {
        let _ = self.saved_term.set(term);
    }

    #[cfg(unix)]
    pub(crate) fn saved_term(&self) -> Option<&libc::termios> {
        self.saved_term.get()
    }

    #[cfg(windows)]
    pub(crate) fn set_saved_console_mode(&self, mode: u32) {
        let _ = self.saved_console_mode.set(mode);
    }

    #[cfg(windows)]
    pub(crate) fn saved_console_mode(&self) -> Option<u32> {
        self.saved_console_mode.get().copied()
    }

    // Only the web host (feature = "web") requests a restart; without the
    // feature nothing sets the flag and this would be dead code.
    #[cfg(feature = "web")]
    pub(crate) fn request_restart(&self) {
        self.restart_requested.store(true, Ordering::Relaxed);
    }

    pub(crate) fn restart_requested(&self) -> bool {
        self.restart_requested.load(Ordering::Relaxed)
    }

    #[cfg(feature = "web")]
    pub(crate) fn send_console_job(&self, job: ConsoleJob) -> Result<(), ()> {
        self.console_jobs.tx.send(job).map_err(|_| ())
    }

    #[cfg(feature = "web")]
    pub(crate) fn take_console_job_receiver(
        &self,
    ) -> Option<std::sync::mpsc::Receiver<ConsoleJob>> {
        self.console_jobs.rx.lock().unwrap().take()
    }
}
