//! Plugin-to-plugin audio links (`plugin connect`) and alias resolution.

use super::PluginManager;
use super::aliases::{alias_base, is_legacy_auto_alias};
use spaph_types::{Result, SpaphError};

impl PluginManager {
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
}
