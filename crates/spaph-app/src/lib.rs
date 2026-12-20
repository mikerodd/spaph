//! Application layer for spaph: plugin management and shared use cases.

mod editor;
mod plugin;
mod plugins;
mod state;

pub use plugins::{
    PluginIdentity, PluginManager, PluginSummary, run_with_timeout, validate_alias,
};
pub use editor::EditorAction;
pub use plugin::{
    LoadedPluginInfo, arm_plugin, load_plugin, ready_plugin, toggle_plugin,
    connect_plugins, disconnect_plugin, disconnect_plugin_routes, unload_plugin,
};
pub use state::{
    App, SceneState, app, config, config_dir, config_file, exe_dir, manager, midi_router,
    plugin_index_path, scene, set_config, set_working_dir, state_dir, working_dir,
};
