//! Core host engine for spaph: plugin manager and command dispatch.

use spaph_plugin::{PluginInfo as SpaphPluginInfo, PluginInstance};
use spaph_types::PluginFormat;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;

mod aliases;
mod lifecycle;
mod links;
mod pool;
mod query;

pub use aliases::validate_alias;

#[derive(Debug, Clone)]
pub struct PluginSummary {
    pub id: u32,
    pub alias: Option<String>,
    /// VST3 class id this instance was loaded from, if any.
    pub class_id: Option<String>,
    /// Plugin whose output feeds this plugin's input (`plugin connect`), if any.
    pub input_from: Option<u32>,
    pub name: String,
    pub vendor: String,
    pub format: PluginFormat,
    pub num_inputs: u32,
    pub num_outputs: u32,
    pub num_params: usize,
    pub gain: f32,
    pub path: PathBuf,
    pub armed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PluginIdentity {
    pub path: PathBuf,
    pub class_id: Option<String>,
}

pub struct LoadedPlugin {
    pub id: u32,
    pub alias: Option<String>,
    /// VST3 class id this instance was loaded from, if any.
    pub class_id: Option<String>,
    /// Source plugin feeding this plugin's audio input. Explicit only (`plugin connect`).
    pub input_from: Option<u32>,
    pub path: PathBuf,
    pub info: SpaphPluginInfo,
    pub instance: std::sync::Arc<std::sync::Mutex<Box<dyn PluginInstance>>>,
    pub midi_queue: std::sync::Arc<std::sync::Mutex<Vec<spaph_types::MidiEvent>>>,
    pub gain: std::sync::Arc<std::sync::Mutex<f32>>,
    /// Armed plugins participate in MIDI/audio/UI. Pool plugins are loaded but inactive.
    pub armed: bool,
}

type LinkListener = std::sync::Arc<dyn Fn(&[(u32, u32)]) + Send + Sync>;

pub struct PluginManager {
    pub(super) plugins: Vec<LoadedPlugin>,
    pub(super) next_id: AtomicU32,
    /// Pool stacks keyed by plugin identity. IDs are for instances currently in the pool.
    pub(super) pool: HashMap<PluginIdentity, Vec<u32>>,
    /// Notified with the current links after any mutation, so derived views (the audio
    /// graph snapshot) cannot drift from the manager's authoritative link state.
    pub(super) link_listener: Option<LinkListener>,
}

impl PluginManager {
    pub fn new() -> Self {
        Self {
            plugins: Vec::new(),
            next_id: AtomicU32::new(1),
            pool: HashMap::new(),
            link_listener: None,
        }
    }

    pub fn set_link_listener(&mut self, listener: impl Fn(&[(u32, u32)]) + Send + Sync + 'static) {
        self.link_listener = Some(std::sync::Arc::new(listener));
    }

    pub(super) fn notify_link_listener(&self) {
        if let Some(listener) = &self.link_listener {
            listener(&self.links());
        }
    }

    /// Summaries of the plugins whose armed state equals `armed`.
    fn list_by_armed(&self, armed: bool) -> Vec<PluginSummary> {
        self.list()
            .into_iter()
            .filter(|p| {
                self.plugins
                    .iter()
                    .find(|lp| lp.id == p.id)
                    .map(|lp| lp.armed == armed)
                    .unwrap_or(false)
            })
            .collect()
    }

    pub fn list_armed(&self) -> Vec<PluginSummary> {
        self.list_by_armed(true)
    }

    pub fn list_pool(&self) -> Vec<PluginSummary> {
        self.list_by_armed(false)
    }

    pub(super) fn position_of(&self, id: u32) -> Option<usize> {
        self.plugins.iter().position(|p| p.id == id)
    }
}

/// Run `f` on a helper thread and wait at most `timeout` for it to finish.
/// Returns `true` if it finished in time. On timeout the thread is left running
/// (the caller is expected to exit the process).
pub fn run_with_timeout<F>(f: F, timeout: std::time::Duration) -> bool
where
    F: FnOnce() + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    rx.recv_timeout(timeout).is_ok()
}

impl Default for PluginManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
