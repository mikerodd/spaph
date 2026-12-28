//! Plugin loading, unloading, pooling, and arming.

use super::{LoadedPlugin, PluginManager, validate_alias};
use spaph_plugin::{PluginFactory, format_from_path};
use spaph_types::{PluginFormat, Result, SpaphError};
use spaph_vst2::Vst2Factory;
use spaph_vst3::Vst3Factory;
use std::path::Path;
use std::sync::atomic::Ordering;

impl PluginManager {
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
}
