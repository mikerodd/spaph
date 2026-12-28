//! Process-wide application state: configuration, scene mode, MIDI router, and plugins.
//!
//! Interface/runtime state (console thread, editor windows, terminal, OSC/stdin
//! threads, script flags) stays in `spaph-cli`.

use crate::plugins::PluginManager;
use crate::scenes::SceneInfo;
use crate::scripts::ScriptInfo;
use crate::sessions::SessionEntry;
use spaph_config::Config;
use spaph_midi_router::{MidiRouter, SystemMidiSource};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock};

/// Engine-facing application state. One instance per process.
pub struct App {
    config: AppState,
    scene: SceneState,
    midi: MidiState,
    plugins: PluginState,
    performance: PerformanceState,
}

static APP: OnceLock<App> = OnceLock::new();

/// The process application state, initialized on first use.
pub fn app() -> &'static App {
    APP.get_or_init(|| App {
        config: AppState::new(),
        scene: SceneState::new(),
        midi: MidiState::new(),
        plugins: PluginState::new(),
        performance: PerformanceState::new(),
    })
}

impl App {
    pub fn set_working_dir(&self, dir: PathBuf) {
        self.config.set_working_dir(dir);
    }

    pub fn working_dir(&self) -> Option<&PathBuf> {
        self.config.working_dir()
    }

    pub fn set_config(&self, file: Option<PathBuf>, dir: PathBuf, cfg: Config) {
        self.config.set_config(file, dir, cfg);
    }

    pub fn config_dir(&self) -> Option<PathBuf> {
        self.config.config_dir()
    }

    pub fn config_file(&self) -> Option<PathBuf> {
        self.config.config_file()
    }

    pub fn config(&self) -> &RwLock<Config> {
        self.config.config()
    }

    pub fn scene(&self) -> &SceneState {
        &self.scene
    }

    pub fn midi_router(&self) -> &MidiRouter {
        self.midi.router()
    }

    pub fn manager(&self) -> &Mutex<PluginManager> {
        self.plugins.manager()
    }

    pub fn performance(&self) -> &PerformanceState {
        &self.performance
    }
}

pub fn config() -> &'static RwLock<Config> {
    app().config()
}

pub fn performance() -> &'static PerformanceState {
    app().performance()
}

pub fn config_path() -> Option<PathBuf> {
    config_file().or_else(|| config_dir().map(|d| d.join(spaph_config::DEFAULT_CONFIG_NAME)))
}

pub fn config_dir() -> Option<PathBuf> {
    app().config_dir()
}

pub fn config_file() -> Option<PathBuf> {
    app().config_file()
}

pub fn working_dir() -> Option<&'static PathBuf> {
    app().working_dir()
}

pub fn set_working_dir(dir: PathBuf) {
    app().set_working_dir(dir);
}

pub fn set_config(file: Option<PathBuf>, dir: PathBuf, cfg: Config) {
    app().set_config(file, dir, cfg);
}

pub fn scene() -> &'static SceneState {
    app().scene()
}

pub fn midi_router() -> &'static MidiRouter {
    app().midi_router()
}

/// The process plugin manager, whose link state drives the audio graph snapshot.
pub fn manager() -> &'static Mutex<PluginManager> {
    app().manager()
}

/// The executable's directory, the default anchor for config and state.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Runtime state is a `state/` directory in the startup working directory
/// (falling back to the exe directory before the working dir is set).
pub fn state_dir() -> PathBuf {
    working_dir()
        .map(|w| w.join("state"))
        .unwrap_or_else(|| exe_dir().join("state"))
}

/// The scanned plugin index used by load-by-name and the web catalog.
pub fn plugin_index_path() -> PathBuf {
    state_dir().join("plugin-index.json")
}

/// What is currently loaded for the performance: the applied rig, the active
/// scene and the active session.
pub struct PerformanceState {
    rig: Mutex<Option<ScriptInfo>>,
    scene: Mutex<Option<SceneInfo>>,
    session: Mutex<Option<SessionEntry>>,
}

impl PerformanceState {
    fn new() -> Self {
        Self {
            rig: Mutex::new(None),
            scene: Mutex::new(None),
            session: Mutex::new(None),
        }
    }

    pub fn rig(&self) -> Option<ScriptInfo> {
        self.rig.lock().unwrap().clone()
    }

    pub fn set_rig(&self, rig: Option<ScriptInfo>) {
        *self.rig.lock().unwrap() = rig;
    }

    pub fn scene(&self) -> Option<SceneInfo> {
        self.scene.lock().unwrap().clone()
    }

    pub fn set_scene(&self, scene: Option<SceneInfo>) {
        *self.scene.lock().unwrap() = scene;
    }

    pub fn session(&self) -> Option<SessionEntry> {
        self.session.lock().unwrap().clone()
    }

    pub fn set_session(&self, session: Option<SessionEntry>) {
        *self.session.lock().unwrap() = session;
    }

    /// Scene ended: forget the scene and its session, keep the rig.
    pub fn clear_scene(&self) {
        *self.scene.lock().unwrap() = None;
        *self.session.lock().unwrap() = None;
    }
}

/// Startup configuration, selected config paths, and the working-directory anchor.
struct AppState {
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

    fn set_working_dir(&self, dir: PathBuf) {
        let _ = self.working_dir.set(dir);
    }

    fn working_dir(&self) -> Option<&PathBuf> {
        self.working_dir.get()
    }

    fn set_config(&self, file: Option<PathBuf>, dir: PathBuf, cfg: Config) {
        let _ = self.config_file.set(file);
        let _ = self.config_dir.set(Some(dir));
        let _ = self.config.set(RwLock::new(cfg));
    }

    fn config_dir(&self) -> Option<PathBuf> {
        self.config_dir.get().and_then(|d| d.clone())
    }

    fn config_file(&self) -> Option<PathBuf> {
        self.config_file.get().and_then(|p| p.clone())
    }

    fn config(&self) -> &RwLock<Config> {
        self.config.get().expect("config initialized")
    }
}

/// Scene-mode flag, allowed sessions, and manifest directory.
pub struct SceneState {
    mode: std::sync::atomic::AtomicBool,
    sessions: Mutex<Vec<PathBuf>>,
    manifest_dir: Mutex<Option<PathBuf>>,
}

impl SceneState {
    fn new() -> Self {
        Self {
            mode: std::sync::atomic::AtomicBool::new(false),
            sessions: Mutex::new(Vec::new()),
            manifest_dir: Mutex::new(None),
        }
    }

    pub fn is_active(&self) -> bool {
        self.mode.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_active(&self, active: bool) {
        self.mode
            .store(active, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn sessions(&self) -> MutexGuard<'_, Vec<PathBuf>> {
        self.sessions.lock().unwrap()
    }

    pub fn manifest_dir(&self) -> MutexGuard<'_, Option<PathBuf>> {
        self.manifest_dir.lock().unwrap()
    }

    pub fn clear(&self) {
        self.sessions.lock().unwrap().clear();
        *self.manifest_dir.lock().unwrap() = None;
    }
}

/// Virtual MIDI router (buses, rig bindings, routes, and worker handles).
struct MidiState {
    router: OnceLock<MidiRouter>,
}

impl MidiState {
    fn new() -> Self {
        Self {
            router: OnceLock::new(),
        }
    }

    fn router(&self) -> &MidiRouter {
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
struct PluginState {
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

    fn manager(&self) -> &Mutex<PluginManager> {
        &self.manager
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_and_working_dir_roundtrip() {
        let dir = PathBuf::from("/tmp/spaph-app-config");
        set_working_dir(PathBuf::from("/tmp/spaph-app-work"));
        set_config(None, dir.clone(), Config::default());
        assert_eq!(working_dir(), Some(&PathBuf::from("/tmp/spaph-app-work")));
        assert_eq!(config_dir(), Some(dir));
        assert!(config_file().is_none());
    }

    #[test]
    fn manager_and_router_are_process_singletons() {
        assert!(std::ptr::eq(manager(), manager()));
        assert!(std::ptr::eq(midi_router(), midi_router()));
    }

    #[test]
    fn scene_state_roundtrip() {
        let scene = SceneState::new();
        assert!(!scene.is_active());
        scene.set_active(true);
        scene
            .sessions()
            .push(PathBuf::from("/tmp/scene/session.spaph"));
        *scene.manifest_dir() = Some(PathBuf::from("/tmp/scene"));
        assert!(scene.is_active());
        assert_eq!(scene.sessions().len(), 1);
        scene.clear();
        assert!(scene.sessions().is_empty());
        assert!(scene.manifest_dir().is_none());
    }
}
