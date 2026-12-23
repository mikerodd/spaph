//! Core host engine for spaph: plugin manager and command dispatch.

use spaph_plugin::{
    PluginFactory, PluginInfo as SpaphPluginInfo, PluginInstance, format_from_path,
};
use spaph_types::{PluginFormat, Result, SpaphError};
use spaph_vst2::Vst2Factory;
use spaph_vst3::Vst3Factory;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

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

/// Check that `alias` can be used as a plugin name: a plain word (ASCII letters, digits,
/// `_` or `-`), not starting with a digit (so it cannot be mistaken for an id), and not the
/// keyword `all`. Matching is case-sensitive.
pub fn validate_alias(alias: &str) -> Result<()> {
    let first_ok = alias
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    let rest_ok = alias
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !first_ok || !rest_ok {
        return Err(SpaphError::Plugin(format!(
            "invalid alias '{}': use letters, digits, '_' or '-', starting with a letter or '_'",
            alias
        )));
    }
    if alias == "all" {
        return Err(SpaphError::Plugin("alias 'all' is reserved".into()));
    }
    Ok(())
}

/// Turn a plugin name into a valid alias base: ASCII letters, digits, `_` and
/// `-`, starting with a letter or `_`, and never the reserved word `all`.
fn alias_base(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out = out.trim_matches('-').to_string();
    if out.is_empty() {
        out = "plugin".to_string();
    }
    if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert_str(0, "p-");
    }
    if out == "all" {
        out.push_str("-plugin");
    }
    out
}

/// The positional fallback names written by older session saves: `p1`, `p2`, … .
fn is_legacy_auto_alias(alias: &str) -> bool {
    alias
        .strip_prefix('p')
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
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
    plugins: Vec<LoadedPlugin>,
    next_id: AtomicU32,
    /// Pool stacks keyed by plugin identity. IDs are for instances currently in the pool.
    pool: HashMap<PluginIdentity, Vec<u32>>,
    /// Notified with the current links after any mutation, so derived views (the audio
    /// graph snapshot) cannot drift from the manager's authoritative link state.
    link_listener: Option<LinkListener>,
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

    fn notify_link_listener(&self) {
        if let Some(listener) = &self.link_listener {
            listener(&self.links());
        }
    }

    fn factory_for(path: &Path) -> Option<Box<dyn PluginFactory>> {
        let fmt = format_from_path(path).or_else(|| {
            if path.is_dir() {
                Some(PluginFormat::Vst3)
            } else {
                None
            }
        })?;
        match fmt {
            PluginFormat::Vst2 => Some(Box::new(Vst2Factory)),
            PluginFormat::Vst3 => Some(Box::new(Vst3Factory)),
        }
    }

    pub fn load(&mut self, path: &Path) -> Result<u32> {
        self.load_as(path, None)
    }

    /// Load a plugin, optionally giving it an alias usable in place of its id.
    /// The alias is validated and checked for uniqueness before the plugin is loaded.
    pub fn load_as(&mut self, path: &Path, alias: Option<&str>) -> Result<u32> {
        self.load_as_with_class(path, alias, None, true)
    }

    pub fn load_as_with_class(
        &mut self,
        path: &Path,
        alias: Option<&str>,
        class_id: Option<&str>,
        armed: bool,
    ) -> Result<u32> {
        if let Some(a) = alias {
            validate_alias(a)?;
            if self.plugins.iter().any(|p| p.alias.as_deref() == Some(a)) {
                return Err(SpaphError::Plugin(format!("alias '{}' already in use", a)));
            }
        }
        let factory = Self::factory_for(path)
            .ok_or_else(|| SpaphError::Plugin("unknown plugin format".into()))?;
        if !factory.can_load(path) {
            // still attempt
        }
        let instance = factory.load_with_class(path, class_id)?;
        let info = instance.info().clone();
        // An armed plugin loaded without a name gets a readable one derived from its
        // plugin name. Pool instances stay unnamed so they do not reserve aliases.
        let alias = match alias {
            Some(a) => Some(a.to_string()),
            None if armed => Some(self.unique_alias(&info.name)),
            None => None,
        };
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.plugins.push(LoadedPlugin {
            id,
            alias,
            class_id: class_id.map(str::to_string),
            input_from: None,
            path: path.to_path_buf(),
            info,
            instance: std::sync::Arc::new(std::sync::Mutex::new(instance)),
            midi_queue: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            gain: std::sync::Arc::new(std::sync::Mutex::new(1.0)),
            armed,
        });
        Ok(id)
    }

    pub fn unload(&mut self, id: u32) -> Result<()> {
        let pos = self
            .plugins
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", id)))?;
        self.plugins.remove(pos);
        // Remove from any pool stack.
        for stack in self.pool.values_mut() {
            stack.retain(|&x| x != id);
        }
        self.pool.retain(|_, v| !v.is_empty());
        // Links that used this plugin as a source now have no input.
        for p in self.plugins.iter_mut() {
            if p.input_from == Some(id) {
                p.input_from = None;
            }
        }
        self.notify_link_listener();
        Ok(())
    }

    pub fn identity_of(&self, id: u32) -> Option<PluginIdentity> {
        self.plugins
            .iter()
            .find(|p| p.id == id)
            .map(|p| PluginIdentity {
                path: p.path.clone(),
                class_id: p.class_id.clone(),
            })
    }

    pub fn pool_stack(&self, identity: &PluginIdentity) -> &[u32] {
        self.pool.get(identity).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn pool_count(&self, identity: &PluginIdentity) -> usize {
        self.pool.get(identity).map(|v| v.len()).unwrap_or(0)
    }

    pub fn pop_pool(&mut self, identity: &PluginIdentity) -> Option<u32> {
        self.pool.get_mut(identity).and_then(Vec::pop)
    }

    pub fn push_pool(&mut self, id: u32) {
        if let Some(identity) = self.identity_of(id) {
            self.pool.entry(identity).or_default().push(id);
        }
    }

    pub fn arm(&mut self, id: u32, alias: Option<&str>) -> Result<()> {
        if let Some(a) = alias {
            validate_alias(a)?;
            if self
                .plugins
                .iter()
                .any(|p| p.id != id && p.alias.as_deref() == Some(a))
            {
                return Err(SpaphError::Plugin(format!("alias '{}' already in use", a)));
            }
        }
        // Bringing a plugin back into service without a name gives it a readable
        // one instead of leaving it anonymous.
        let auto = if alias.is_none() {
            let base = self
                .plugins
                .iter()
                .find(|p| p.id == id && p.alias.is_none())
                .map(|p| p.info.name.clone());
            base.map(|b| self.unique_alias(&b))
        } else {
            None
        };
        let p = self
            .plugins
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", id)))?;
        if let Some(a) = alias {
            p.alias = Some(a.to_string());
        } else if p.alias.is_none() {
            p.alias = auto;
        }
        if !p.armed {
            p.armed = true;
            // Remove from pool stacks when arming.
            for stack in self.pool.values_mut() {
                stack.retain(|&x| x != id);
            }
            self.pool.retain(|_, v| !v.is_empty());
            if let Ok(mut inst) = p.instance.lock() {
                let _ = inst.activate();
            }
        }
        Ok(())
    }

    pub fn ready(&mut self, id: u32) -> Result<()> {
        {
            let p = self
                .plugins
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", id)))?;
            // A plugin moved to the pool keeps no audio links, armed or not.
            p.input_from = None;
        }
        let id_copy = id;
        for other in self.plugins.iter_mut() {
            if other.input_from == Some(id_copy) {
                other.input_from = None;
            }
        }
        // reactivate borrow for the armed-state change
        let p = self
            .plugins
            .iter_mut()
            .find(|p| p.id == id_copy)
            .expect("plugin exists");
        if p.armed {
            p.armed = false;
            p.alias = None;
            if let Some(p) = self.plugins.iter_mut().find(|p| p.id == id_copy) {
                if let Ok(mut inst) = p.instance.lock() {
                    inst.deactivate();
                }
                let identity = PluginIdentity {
                    path: p.path.clone(),
                    class_id: p.class_id.clone(),
                };
                self.pool.entry(identity).or_default().push(id_copy);
            }
            self.notify_link_listener();
            return Ok(());
        }
        self.notify_link_listener();
        Ok(())
    }

    pub fn list_armed(&self) -> Vec<PluginSummary> {
        self.list()
            .into_iter()
            .filter(|p| {
                self.plugins
                    .iter()
                    .find(|lp| lp.id == p.id)
                    .map(|lp| lp.armed)
                    .unwrap_or(false)
            })
            .collect()
    }

    pub fn list_pool(&self) -> Vec<PluginSummary> {
        self.list()
            .into_iter()
            .filter(|p| {
                self.plugins
                    .iter()
                    .find(|lp| lp.id == p.id)
                    .map(|lp| !lp.armed)
                    .unwrap_or(false)
            })
            .collect()
    }

    fn position_of(&self, id: u32) -> Option<usize> {
        self.plugins.iter().position(|p| p.id == id)
    }

    /// Make `source`'s output the audio input of `target`. Replaces any previous source of
    /// `target`. Fan-out (one source, several targets) is allowed. Nothing changes on error.
    pub fn connect(&mut self, source: u32, target: u32) -> Result<()> {
        if self.position_of(source).is_none() {
            return Err(SpaphError::NotFound(format!(
                "no plugin with id {}",
                source
            )));
        }
        let dst = self
            .position_of(target)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", target)))?;
        if source == target {
            return Err(SpaphError::Plugin(format!(
                "plugin {} cannot feed itself",
                source
            )));
        }
        if self.plugins[dst].info.num_inputs == 0 {
            return Err(SpaphError::Plugin(format!(
                "plugin {} has no audio inputs",
                target
            )));
        }
        // Walk upstream from the source: a link makes `target` a source of itself if the chain
        // already reaches it. Each plugin has one source, so the walk is a simple list.
        let mut cur = Some(source);
        let mut steps = 0;
        while let Some(id) = cur {
            if id == target {
                return Err(SpaphError::Plugin(format!(
                    "connecting {} to {} would create a cycle",
                    source, target
                )));
            }
            steps += 1;
            if steps > self.plugins.len() {
                break;
            }
            cur = self.plugins[self.position_of(id).unwrap()].input_from;
        }
        self.plugins[dst].input_from = Some(source);
        self.notify_link_listener();
        Ok(())
    }

    /// Remove the audio input link of `target`.
    pub fn disconnect(&mut self, target: u32) -> Result<()> {
        let dst = self
            .position_of(target)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", target)))?;
        if self.plugins[dst].input_from.take().is_none() {
            return Err(SpaphError::Plugin(format!(
                "plugin {} has no input connection",
                target
            )));
        }
        self.notify_link_listener();
        Ok(())
    }

    /// The source feeding `id`, if any.
    pub fn input_source(&self, id: u32) -> Option<u32> {
        self.position_of(id)
            .and_then(|i| self.plugins[i].input_from)
    }

    /// All links as `(target, source)` pairs.
    pub fn links(&self) -> Vec<(u32, u32)> {
        self.plugins
            .iter()
            .filter_map(|p| p.input_from.map(|s| (p.id, s)))
            .collect()
    }

    /// Resolve a command argument to a plugin id. A numeric token is the id itself; anything
    /// else is looked up as an alias (case-sensitive). Returns `None` if no plugin matches.
    pub fn resolve(&self, token: &str) -> Option<u32> {
        if let Ok(id) = token.parse::<u32>() {
            return Some(id);
        }
        self.plugins
            .iter()
            .find(|p| p.alias.as_deref() == Some(token))
            .map(|p| p.id)
    }

    /// A free alias derived from `name`: the sanitized name, or `-2`, `-3`, ... when
    /// it is already taken. Uniqueness is case-insensitive so `Dexed` and `dexed`
    /// never coexist by accident.
    pub(crate) fn unique_alias(&self, name: &str) -> String {
        let base = alias_base(name);
        let taken = |candidate: &str| {
            self.plugins.iter().any(|p| {
                p.alias
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(candidate))
            })
        };
        if !taken(&base) {
            return base;
        }
        let mut n = 2;
        loop {
            let candidate = format!("{}-{}", base, n);
            if !taken(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    /// Replace legacy positional aliases (`p1`, `p2`, …) and fill missing ones with
    /// readable names derived from each armed plugin's name. Returns how many
    /// plugins were renamed.
    pub fn normalize_aliases(&mut self) -> usize {
        for p in self.plugins.iter_mut() {
            if p.armed && p.alias.as_deref().is_some_and(is_legacy_auto_alias) {
                p.alias = None;
            }
        }
        let mut renamed = 0;
        for i in 0..self.plugins.len() {
            if !self.plugins[i].armed || self.plugins[i].alias.is_some() {
                continue;
            }
            let name = self.plugins[i].info.name.clone();
            self.plugins[i].alias = Some(self.unique_alias(&name));
            renamed += 1;
        }
        renamed
    }

    pub fn list(&self) -> Vec<PluginSummary> {
        self.plugins
            .iter()
            .map(|p| PluginSummary {
                id: p.id,
                alias: p.alias.clone(),
                class_id: p.class_id.clone(),
                input_from: p.input_from,
                name: p.info.name.clone(),
                vendor: p.info.vendor.clone(),
                format: p.info.format,
                num_inputs: p.info.num_inputs,
                num_outputs: p.info.num_outputs,
                num_params: p.info.params.len(),
                gain: *p.gain.lock().unwrap(),
                path: p.path.clone(),
                armed: p.armed,
            })
            .collect()
    }

    pub fn get_instance(
        &self,
        id: u32,
    ) -> Option<std::sync::Arc<std::sync::Mutex<Box<dyn PluginInstance>>>> {
        self.plugins
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.instance.clone())
    }

    pub fn get_midi_queue(
        &self,
        id: u32,
    ) -> Option<std::sync::Arc<std::sync::Mutex<Vec<spaph_types::MidiEvent>>>> {
        self.plugins
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.midi_queue.clone())
    }

    pub fn list_presets(&self, id: u32) -> Result<Vec<String>> {
        let p = self
            .plugins
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", id)))?;
        Ok(p.info.presets.clone())
    }

    pub fn select_preset(&mut self, id: u32, index: usize) -> Result<()> {
        let p = self
            .plugins
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", id)))?;
        if index >= p.info.presets.len() {
            return Err(SpaphError::Plugin("preset index out of range".into()));
        }
        p.instance.lock().unwrap().select_preset(index)
    }

    pub fn get_gain(&self, id: u32) -> Result<f32> {
        let p = self
            .plugins
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", id)))?;
        Ok(*p.gain.lock().unwrap())
    }

    pub fn set_gain(&self, id: u32, value: f32) -> Result<()> {
        let p = self
            .plugins
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| SpaphError::NotFound(format!("no plugin with id {}", id)))?;
        *p.gain.lock().unwrap() = value;
        Ok(())
    }

    pub fn get_gain_handle(&self, id: u32) -> Option<std::sync::Arc<std::sync::Mutex<f32>>> {
        self.plugins
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.gain.clone())
    }

    pub fn count(&self) -> usize {
        self.plugins.len()
    }

    /// Remove every plugin and return them, so the caller decides when they are dropped.
    /// Dropping a plugin runs its full VST3/VST2 teardown.
    pub fn take_all(&mut self) -> Vec<LoadedPlugin> {
        self.pool.clear();
        let plugins = std::mem::take(&mut self.plugins);
        self.notify_link_listener();
        plugins
    }

    /// Reset the id counter to 1 when no plugins remain. Used after `plugin unload all`
    /// so a subsequently loaded session gets predictable 1-based ids.
    pub fn reset_next_id(&mut self) {
        if self.plugins.is_empty() {
            self.next_id.store(1, Ordering::SeqCst);
        }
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
mod tests {
    use super::*;
    use spaph_plugin::{ParamInfo, PluginInfo as PI, PluginInstance};
    use spaph_types::PluginFormat;
    use std::path::PathBuf;

    struct MockPlugin {
        info: PI,
    }
    impl PluginInstance for MockPlugin {
        fn info(&self) -> &PI {
            &self.info
        }
        fn set_sample_rate(&mut self, _sr: f64) {}
        fn activate(&mut self) -> Result<()> {
            Ok(())
        }
        fn deactivate(&mut self) {}
        fn process(&mut self, _i: &[&[f32]], _o: &mut [&mut [f32]], _n: usize) {}
        fn get_param(&self, _index: u32) -> f64 {
            0.0
        }
        fn set_param(&mut self, _index: u32, _value: f64) {}
        fn save_state(&self) -> Result<Vec<u8>> {
            Ok(vec![])
        }
        fn load_state(&mut self, _data: &[u8]) -> Result<()> {
            Ok(())
        }
    }

    fn mock_info() -> PI {
        PI {
            name: "Mock".into(),
            vendor: "Test".into(),
            version: "1".into(),
            format: PluginFormat::Vst3,
            num_inputs: 2,
            num_outputs: 2,
            params: vec![ParamInfo {
                index: 0,
                name: "p".into(),
                default_value: 0.5,
                min: 0.0,
                max: 1.0,
            }],
            presets: vec!["Preset A".into(), "Preset B".into(), "Preset C".into()],
        }
    }

    // Helper to insert a mock directly
    fn insert_mock(mgr: &mut PluginManager) -> u32 {
        let id = mgr.next_id.fetch_add(1, Ordering::SeqCst);
        mgr.plugins.push(LoadedPlugin {
            id,
            alias: None,
            class_id: None,
            input_from: None,
            path: PathBuf::from("/mock"),
            info: mock_info(),
            instance: std::sync::Arc::new(std::sync::Mutex::new(Box::new(MockPlugin {
                info: mock_info(),
            }))),
            midi_queue: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            gain: std::sync::Arc::new(std::sync::Mutex::new(1.0)),
            armed: true,
        });
        id
    }

    #[test]
    fn ready_moves_plugin_to_pool() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        assert!(mgr.ready(id).is_ok());
        let p = mgr.list().into_iter().find(|p| p.id == id).unwrap();
        assert!(!p.armed);
        assert_eq!(
            mgr.pool_count(&PluginIdentity {
                path: PathBuf::from("/mock"),
                class_id: None,
            }),
            1
        );
    }

    #[test]
    fn arm_plugin_sets_armed() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        mgr.ready(id).unwrap();
        assert!(mgr.arm(id, Some("synth")).is_ok());
        let p = mgr.list().into_iter().find(|p| p.id == id).unwrap();
        assert!(p.armed);
        assert_eq!(p.alias.as_deref(), Some("synth"));
        assert_eq!(
            mgr.pool_count(&PluginIdentity {
                path: PathBuf::from("/mock"),
                class_id: None,
            }),
            0
        );
    }

    #[test]
    fn pop_pool_returns_instance() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        mgr.ready(id).unwrap();
        let ident = PluginIdentity {
            path: PathBuf::from("/mock"),
            class_id: None,
        };
        assert_eq!(mgr.pop_pool(&ident), Some(id));
        assert_eq!(mgr.pop_pool(&ident), None);
    }

    #[test]
    fn empty_manager() {
        let mgr = PluginManager::new();
        assert!(mgr.list().is_empty());
        assert_eq!(mgr.count(), 0);
    }

    #[test]
    fn insert_and_list() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        assert_eq!(id, 1);
        let list = mgr.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, 1);
        assert_eq!(list[0].name, "Mock");
        assert_eq!(list[0].num_params, 1);
    }

    #[test]
    fn multiple_instances_get_distinct_ids() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        assert_ne!(a, b);
        assert_eq!(mgr.count(), 2);
    }

    #[test]
    fn reset_next_id_only_when_empty() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        assert_eq!(a, 1);
        // not empty: no reset
        mgr.reset_next_id();
        let b = insert_mock(&mut mgr);
        assert_eq!(b, 2);
        // unload all
        let all = mgr.take_all();
        drop(all);
        mgr.reset_next_id();
        let c = insert_mock(&mut mgr);
        assert_eq!(c, 1);
    }

    #[test]
    fn unload_removes() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        assert!(mgr.unload(id).is_ok());
        assert!(mgr.list().is_empty());
    }

    #[test]
    fn unload_unknown_errors() {
        let mut mgr = PluginManager::new();
        assert!(mgr.unload(999).is_err());
    }

    #[test]
    fn alias_resolves_to_id() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        mgr.plugins[0].alias = Some("synth".into());
        assert_eq!(mgr.resolve("synth"), Some(id));
    }

    #[test]
    fn numeric_token_resolves_to_id_even_if_unknown() {
        let mgr = PluginManager::new();
        assert_eq!(mgr.resolve("7"), Some(7));
    }

    #[test]
    fn unknown_alias_does_not_resolve() {
        let mut mgr = PluginManager::new();
        insert_mock(&mut mgr);
        assert_eq!(mgr.resolve("nosuch"), None);
    }

    #[test]
    fn alias_is_case_sensitive() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        mgr.plugins[0].alias = Some("Synth".into());
        assert_eq!(mgr.resolve("Synth"), Some(id));
        assert_eq!(mgr.resolve("synth"), None);
    }

    #[test]
    fn validate_alias_accepts_plain_words() {
        for a in ["amsynth", "synth_1", "a-b", "_x", "Pad2"] {
            assert!(validate_alias(a).is_ok(), "{a}");
        }
    }

    #[test]
    fn validate_alias_rejects_bad_names() {
        for a in ["", "1synth", "-x", "all", "my synth", "a/b", "é", "a.b"] {
            assert!(validate_alias(a).is_err(), "{a:?} should be rejected");
        }
    }

    #[test]
    fn auto_alias_sanitizes_plugin_names() {
        let mgr = PluginManager::new();
        assert_eq!(mgr.unique_alias("Surge XT"), "Surge-XT");
        assert_eq!(mgr.unique_alias("A/B Tester x2 Mono"), "A-B-Tester-x2-Mono");
        assert_eq!(mgr.unique_alias("3BandSplitter"), "p-3BandSplitter");
        assert_eq!(mgr.unique_alias("all"), "all-plugin");
        assert_eq!(mgr.unique_alias("é"), "plugin");
        assert_eq!(mgr.unique_alias("TAL-U-NO-LX"), "TAL-U-NO-LX");
        for name in ["Surge XT", "3BandSplitter", "all", "é"] {
            assert!(validate_alias(&mgr.unique_alias(name)).is_ok(), "{name}");
        }
    }

    #[test]
    fn normalize_aliases_replaces_legacy_positional_names() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        let c = insert_mock(&mut mgr);
        mgr.plugins[0].alias = Some("p1".into());
        mgr.plugins[1].alias = Some("lead".into());
        mgr.plugins[2].alias = Some("p3".into());
        assert_eq!(mgr.normalize_aliases(), 2);
        let alias = |id| {
            mgr.list()
                .into_iter()
                .find(|p| p.id == id)
                .unwrap()
                .alias
                .unwrap()
        };
        assert_eq!(alias(a), "Mock");
        assert_eq!(alias(b), "lead");
        assert_eq!(alias(c), "Mock-2");
    }

    #[test]
    fn auto_alias_suffixes_duplicates() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);

        let first = mgr.unique_alias("Mock");
        assert_eq!(first, "Mock");
        mgr.plugins[0].alias = Some(first);

        // Case-insensitive uniqueness: `mock` blocks `Mock` too.
        mgr.plugins[0].alias = Some("mock".into());
        assert_eq!(mgr.unique_alias("Mock"), "Mock-2");

        // Arming unnamed plugins hands out the same names.
        mgr.plugins[0].alias = None;
        mgr.arm(a, None).unwrap();
        mgr.arm(b, None).unwrap();
        let aliases: Vec<String> = mgr
            .list()
            .into_iter()
            .filter(|p| p.id == a || p.id == b)
            .filter_map(|p| p.alias)
            .collect();
        assert_eq!(aliases, ["Mock", "Mock-2"]);
    }

    #[test]
    fn alias_released_after_unload() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        mgr.plugins[0].alias = Some("synth".into());
        mgr.unload(id).unwrap();
        assert_eq!(mgr.resolve("synth"), None);
        // The name is free again (a later load would not be a duplicate).
        assert!(
            mgr.plugins
                .iter()
                .all(|p| p.alias.as_deref() != Some("synth"))
        );
    }

    #[test]
    fn load_as_rejects_invalid_alias_before_loading() {
        let mut mgr = PluginManager::new();
        let err = mgr
            .load_as(Path::new("/no/such.vst3"), Some("1bad"))
            .unwrap_err();
        assert!(err.to_string().contains("invalid alias"), "{err}");
    }

    #[test]
    fn load_as_rejects_duplicate_alias_before_loading() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        mgr.plugins[0].alias = Some("synth".into());
        let err = mgr
            .load_as(Path::new("/no/such.vst3"), Some("synth"))
            .unwrap_err();
        assert!(err.to_string().contains("already in use"), "{err}");
        assert_eq!(mgr.resolve("synth"), Some(id));
    }

    fn insert_mock_inputs(mgr: &mut PluginManager, inputs: u32) -> u32 {
        let id = insert_mock(mgr);
        mgr.plugins.last_mut().unwrap().info.num_inputs = inputs;
        id
    }

    #[test]
    fn connect_sets_input_source() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        assert_eq!(mgr.input_source(b), Some(a));
        assert_eq!(mgr.links(), vec![(b, a)]);
    }

    #[test]
    fn connect_rejects_self_link() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        assert!(mgr.connect(a, a).is_err());
        assert!(mgr.links().is_empty());
    }

    #[test]
    fn connect_rejects_unknown_plugins() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        assert!(
            mgr.connect(999, a)
                .unwrap_err()
                .to_string()
                .contains("no plugin with id 999")
        );
        assert!(mgr.connect(a, 999).is_err());
        assert!(mgr.links().is_empty());
    }

    #[test]
    fn connect_rejects_target_without_audio_inputs() {
        let mut mgr = PluginManager::new();
        let synth = insert_mock(&mut mgr);
        let instrument = insert_mock_inputs(&mut mgr, 0);
        let err = mgr.connect(synth, instrument).unwrap_err().to_string();
        assert!(err.contains("has no audio inputs"), "{err}");
        assert!(mgr.links().is_empty());
    }

    #[test]
    fn connect_rejects_cycle_without_changing_state() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        let c = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        mgr.connect(b, c).unwrap();
        let err = mgr.connect(c, a).unwrap_err().to_string();
        assert!(err.contains("would create a cycle"), "{err}");
        assert_eq!(mgr.links(), vec![(b, a), (c, b)]);
    }

    #[test]
    fn fan_out_is_allowed() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        let c = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        mgr.connect(a, c).unwrap();
        assert_eq!(mgr.input_source(b), Some(a));
        assert_eq!(mgr.input_source(c), Some(a));
    }

    #[test]
    fn connect_replaces_existing_source() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        let c = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        mgr.connect(c, b).unwrap();
        assert_eq!(mgr.input_source(b), Some(c));
        assert_eq!(mgr.links(), vec![(b, c)]);
    }

    #[test]
    fn disconnect_removes_link() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        mgr.disconnect(b).unwrap();
        assert_eq!(mgr.input_source(b), None);
        assert!(mgr.links().is_empty());
    }

    #[test]
    fn disconnect_unlinked_plugin_errors() {
        let mut mgr = PluginManager::new();
        let b = insert_mock(&mut mgr);
        let err = mgr.disconnect(b).unwrap_err().to_string();
        assert!(err.contains("has no input connection"), "{err}");
    }

    #[test]
    fn disconnect_unknown_plugin_errors() {
        let mut mgr = PluginManager::new();
        assert!(mgr.disconnect(999).is_err());
    }

    #[test]
    fn unload_of_source_clears_downstream_link() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        mgr.unload(a).unwrap();
        assert_eq!(mgr.input_source(b), None);
        assert!(mgr.links().is_empty());
    }

    #[test]
    fn unload_of_target_removes_its_link() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        mgr.unload(b).unwrap();
        assert!(mgr.links().is_empty());
    }

    #[test]
    fn ready_clears_links_even_for_an_unarmed_plugin() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        mgr.arm(b, None).unwrap();
        mgr.connect(a, b).unwrap();
        assert_eq!(mgr.input_source(b), Some(a));
        // b is armed, a is not: moving a to the pool still drops the link.
        mgr.ready(a).unwrap();
        assert_eq!(mgr.input_source(b), None);
        assert!(mgr.links().is_empty());
    }

    #[test]
    fn link_listener_sees_every_link_change() {
        type SeenLinks = std::sync::Arc<std::sync::Mutex<Vec<Vec<(u32, u32)>>>>;
        let mut mgr = PluginManager::new();
        let seen: SeenLinks = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_clone = seen.clone();
        mgr.set_link_listener(move |links| seen_clone.lock().unwrap().push(links.to_vec()));
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        mgr.disconnect(b).unwrap();
        mgr.connect(a, b).unwrap();
        mgr.ready(a).unwrap();
        mgr.connect(a, b).unwrap();
        mgr.unload(a).unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                vec![(b, a)],
                vec![],
                vec![(b, a)],
                vec![],
                vec![(b, a)],
                vec![],
            ]
        );
    }

    #[test]
    fn list_reports_input_source() {
        let mut mgr = PluginManager::new();
        let a = insert_mock(&mut mgr);
        let b = insert_mock(&mut mgr);
        mgr.connect(a, b).unwrap();
        let list = mgr.list();
        assert_eq!(list[0].input_from, None);
        assert_eq!(list[1].input_from, Some(a));
    }

    #[test]
    fn list_presets_returns_names() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        let ps = mgr.list_presets(id).unwrap();
        assert_eq!(ps.len(), 3);
        assert_eq!(ps[0], "Preset A");
    }

    #[test]
    fn list_presets_unknown_errors() {
        let mgr = PluginManager::new();
        assert!(mgr.list_presets(999).is_err());
    }

    #[test]
    fn select_preset_valid() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        assert!(mgr.select_preset(id, 0).is_ok());
    }

    #[test]
    fn select_preset_out_of_range() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        assert!(mgr.select_preset(id, 3).is_err());
    }

    #[test]
    fn select_preset_unknown_errors() {
        let mut mgr = PluginManager::new();
        assert!(mgr.select_preset(999, 0).is_err());
    }

    #[test]
    fn gain_defaults_to_one() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        assert_eq!(mgr.get_gain(id).unwrap(), 1.0);
    }

    #[test]
    fn set_gain_roundtrip() {
        let mut mgr = PluginManager::new();
        let id = insert_mock(&mut mgr);
        mgr.set_gain(id, 0.42).unwrap();
        assert!((mgr.get_gain(id).unwrap() - 0.42).abs() < 1e-6);
    }

    #[test]
    fn take_all_empties_manager() {
        let mut mgr = PluginManager::new();
        insert_mock(&mut mgr);
        insert_mock(&mut mgr);
        let taken = mgr.take_all();
        assert_eq!(taken.len(), 2);
        assert_eq!(mgr.count(), 0);
        assert!(mgr.list().is_empty());
    }

    #[test]
    fn run_with_timeout_finishes_in_time() {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let d = done.clone();
        let ok = run_with_timeout(
            move || d.store(true, std::sync::atomic::Ordering::SeqCst),
            std::time::Duration::from_secs(5),
        );
        assert!(ok);
        assert!(done.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn run_with_timeout_gives_up_on_hang() {
        let start = std::time::Instant::now();
        let ok = run_with_timeout(
            || std::thread::sleep(std::time::Duration::from_secs(30)),
            std::time::Duration::from_millis(200),
        );
        assert!(!ok);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn gain_unknown_errors() {
        let mgr = PluginManager::new();
        assert!(mgr.get_gain(999).is_err());
        assert!(mgr.set_gain(999, 1.0).is_err());
    }
}
