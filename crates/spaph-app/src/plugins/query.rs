//! Read-only plugin queries: listing, instances, presets, and gains.

use super::{LoadedPlugin, PluginManager, PluginSummary};
use spaph_plugin::PluginInstance;
use spaph_types::{Result, SpaphError};
use std::sync::atomic::Ordering;

impl PluginManager {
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
