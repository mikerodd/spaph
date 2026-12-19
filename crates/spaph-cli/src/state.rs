//! Process-wide service state used by the CLI front-ends.
//!
//! Each service owns its own fields behind a single `OnceLock`, so the command layer
//! accesses state through methods instead of loose module-level statics.

use spaph_config::Config;
use spaph_core::PluginManager;
use spaph_midi_router::{MidiRouter, SystemMidiSource};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};

/// All process-wide services for the CLI front-ends.
pub(crate) struct Services {
    app: AppState,
    execution: ExecutionState,
    scene: SceneState,
    midi: MidiState,
    plugins: PluginState,
}

static SERVICES: OnceLock<Services> = OnceLock::new();

pub(crate) fn services() -> &'static Services {
    SERVICES.get_or_init(|| Services {
        app: AppState::new(),
        execution: ExecutionState::new(),
        scene: SceneState::new(),
        midi: MidiState::new(),
        plugins: PluginState::new(),
    })
}

pub(crate) fn app() -> &'static AppState {
    &services().app
}

pub(crate) fn execution() -> &'static ExecutionState {
    &services().execution
}

pub(crate) fn scene() -> &'static SceneState {
    &services().scene
}

pub(crate) fn midi() -> &'static MidiState {
    &services().midi
}

pub(crate) fn plugins() -> &'static PluginState {
    &services().plugins
}

/// Startup configuration, selected config paths, and the working-directory anchor.
pub(crate) struct AppState {
    config: OnceLock<RwLock<Config>>,
    config_dir: OnceLock<Option<PathBuf>>,
    config_file: OnceLock<Option<PathBuf>>,
    working_dir: OnceLock<PathBuf>,
}

impl AppState {
    fn new() -> Self {
        Self {
            config: OnceLock::new(),
            config_dir: OnceLock::new(),
            config_file: OnceLock::new(),
            working_dir: OnceLock::new(),
        }
    }

    pub(crate) fn set_working_dir(&self, dir: PathBuf) {
        let _ = self.working_dir.set(dir);
    }

    pub(crate) fn working_dir(&self) -> Option<&PathBuf> {
        self.working_dir.get()
    }

    pub(crate) fn set_config(&self, file: Option<PathBuf>, dir: PathBuf, cfg: Config) {
        let _ = self.config_file.set(file);
        let _ = self.config_dir.set(Some(dir));
        let _ = self.config.set(RwLock::new(cfg));
    }

    pub(crate) fn config_dir(&self) -> Option<PathBuf> {
        self.config_dir.get().and_then(|d| d.clone())
    }

    pub(crate) fn config_file(&self) -> Option<PathBuf> {
        self.config_file.get().and_then(|p| p.clone())
    }

    pub(crate) fn config(&self) -> &RwLock<Config> {
        self.config.get().expect("config initialized")
    }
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

/// Scene-mode flag, allowed sessions, and manifest directory.
pub(crate) struct SceneState {
    mode: AtomicBool,
    sessions: Mutex<Vec<PathBuf>>,
    manifest_dir: Mutex<Option<PathBuf>>,
}

impl SceneState {
    fn new() -> Self {
        Self {
            mode: AtomicBool::new(false),
            sessions: Mutex::new(Vec::new()),
            manifest_dir: Mutex::new(None),
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.mode.load(Ordering::Relaxed)
    }

    pub(crate) fn set_active(&self, active: bool) {
        self.mode.store(active, Ordering::Relaxed);
    }

    pub(crate) fn sessions(&self) -> MutexGuard<'_, Vec<PathBuf>> {
        self.sessions.lock().unwrap()
    }

    pub(crate) fn manifest_dir(&self) -> MutexGuard<'_, Option<PathBuf>> {
        self.manifest_dir.lock().unwrap()
    }

    pub(crate) fn clear(&self) {
        self.sessions.lock().unwrap().clear();
        *self.manifest_dir.lock().unwrap() = None;
    }
}

/// Virtual MIDI router (buses, rig bindings, routes, and worker handles).
pub(crate) struct MidiState {
    router: OnceLock<MidiRouter>,
}

impl MidiState {
    fn new() -> Self {
        Self {
            router: OnceLock::new(),
        }
    }

    pub(crate) fn router(&self) -> &MidiRouter {
        self.router.get_or_init(|| {
            MidiRouter::new(
                Arc::new(SystemMidiSource),
                spaph_config::DEFAULT_VIRTUAL_MIDI_COUNT,
            )
        })
    }
}

/// Loaded plugin manager. The manager owns the authoritative audio links and pushes
/// every change into the audio graph snapshot.
pub(crate) struct PluginState {
    manager: Mutex<PluginManager>,
}

impl PluginState {
    fn new() -> Self {
        let mut mgr = PluginManager::new();
        mgr.set_link_listener(spaph_audio::set_links);
        Self {
            manager: Mutex::new(mgr),
        }
    }

    pub(crate) fn manager(&self) -> &Mutex<PluginManager> {
        &self.manager
    }
}
