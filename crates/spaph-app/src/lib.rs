//! Application layer for spaph: plugin management and shared use cases.

mod plugin;
mod plugins;
mod state;

pub use plugins::{
    LoadedPlugin, PluginIdentity, PluginManager, PluginSummary, run_with_timeout, validate_alias,
};
pub use plugin::{
    connect_plugins, disconnect_plugin, disconnect_plugin_routes, unload_plugin,
};
pub use state::{
    App, SceneState, app, config, config_dir, config_file, manager, midi_router, scene, set_config,
    set_working_dir, working_dir,
};
