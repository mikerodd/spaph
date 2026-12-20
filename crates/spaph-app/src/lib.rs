//! Application layer for spaph: plugin management and shared use cases.

mod editor;
mod midi;
mod plugin;
mod plugins;
mod state;

pub use plugins::{
    PluginIdentity, PluginManager, PluginSummary, run_with_timeout, validate_alias,
};
pub use editor::EditorAction;
pub use midi::{MidiConnectReport, connect_midi, disconnect_all_midi};
pub use plugin::{
    DefaultConnections, LoadedPluginInfo, all_ids, arm_plugin, armed_ids, connect_defaults,
    load_plugin, move_to_pool, ready_plugin,
    reset_next_id, toggle_plugin,
    connect_plugins, disconnect_plugin, unload_plugin,
};
pub use state::{
    App, SceneState, app, config, config_dir, config_file, exe_dir, manager, midi_router,
    plugin_index_path, scene, set_config, set_working_dir, state_dir, working_dir,
};
