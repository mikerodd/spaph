//! The pool: parked instances, arming, and readying.

use super::{PluginIdentity, PluginManager, validate_alias};
use spaph_types::{Result, SpaphError};

impl PluginManager {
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
}
