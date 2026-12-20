//! Application layer for spaph: plugin management and shared use cases.

mod plugins;

pub use plugins::{
    LoadedPlugin, PluginIdentity, PluginManager, PluginSummary, run_with_timeout, validate_alias,
};
