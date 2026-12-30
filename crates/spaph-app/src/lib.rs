//! Application layer for spaph: plugin management and shared use cases.

mod audio;
mod backing;
mod catalog;
mod defaults;
mod editor;
mod error;
mod midi;
mod plugin;
mod plugins;
mod presets;
mod rig;
mod scene;
mod scenes;
mod scripts;
mod session;
mod sessions;
mod state;
mod transport;

pub use audio::{
    AudioBackendView, AudioSettingsView, audio_output_name, audio_outputs, audio_settings,
    connect_plugin_to_audio, disconnect_plugin_from_audio, match_device, resolve_device_arg,
    set_audio_output,
};
pub use backing::{
    BackingStatusView, BackingTrackView, backing_begin, backing_load, backing_meter, backing_pause,
    backing_play, backing_seek_relative, backing_seek_to, backing_set_gain, backing_status,
    backing_stop, backing_track_exists, backing_tracks, backing_unload,
};
pub use catalog::{
    ScanReport, ensure_web_ids, fav_add, fav_file_path, fav_list, fav_remove,
    find_index_entry_by_name, find_index_entry_by_web_id, list_available, load_favorites,
    opaque_id, read_plugin_index, resolve_plugin_ref, resolve_working_path, save_config_defaults,
    save_favorites, scan_plugins, scan_presets, web_plugin_id,
};
pub use defaults::{Defaults, defaults, set_defaults, vnc_port};
pub use editor::EditorAction;
pub use error::{AppError, AppResult};
pub use midi::{
    MidiBindingView, MidiConnectReport, MidiSnapshot, bind_midi_bus, connect_midi,
    disconnect_all_midi, disconnect_midi_route, midi_bindings, midi_input_ports,
    replace_midi_route, restore_bindings, snapshot_bindings, unbind_midi_bus,
};
pub use plugin::{
    DefaultConnections, LoadedPluginInfo, MeterView, MidiRouteView, ParamView, PluginView, all_ids,
    all_plugin_views, arm_plugin, armed_ids, armed_plugin_views, connect_auto, connect_plugins,
    disconnect_plugin, get_parameter, has_plugin, list_parameters, list_presets, load_plugin,
    load_preset, meter_snapshot, move_to_pool, normalize_plugin_aliases, plugin_view,
    pool_plugin_views, ready_plugin, reset_next_id, resolve_plugin, save_preset, select_preset,
    set_parameter, set_plugin_gain, toggle_plugin, unload_plugin,
};
pub use plugins::{PluginIdentity, PluginManager, PluginSummary, run_with_timeout, validate_alias};
pub use presets::{
    LoadedPreset, PresetEntry, PresetSource, apply_session_presets, capture_plugin_preset,
    list_plugin_presets, load_plugin_preset, plugin_preset_dir, session_plugin_preset,
    validate_preset_name,
};
pub use rig::{
    RigSnapshot, delete_rig, restore as restore_rig, rig_catalog, save_rig,
    snapshot as snapshot_rig,
};
pub use scene::{scene_end, scene_start};
pub use scenes::{
    SceneEntry, SceneInfo, SessionInfo, SheetRef, scan_scenes, scene_by_id, scene_catalog,
};
pub use scripts::{
    ScriptInfo, display_name, kind_label, scan_scripts, script_catalog, scripts_of_kind,
};
pub use session::{
    SessionPresetEntry, SessionSaveReport, collect_plugins_from_session, complete_session_load,
    load_session, prepare_session_entry, prepare_session_load, save_session, save_session_dir,
    session_preset_entries, validate_session_name, zip_directory,
};
pub use sessions::{SessionEntry, mark_session_loaded, session_by_id, session_catalog};
pub use state::{
    App, PerformanceState, SceneState, app, config, config_dir, config_file, config_path, exe_dir,
    manager, midi_router, performance, plugin_index_path, scene, set_config, set_working_dir,
    state_dir, working_dir,
};
pub use transport::{
    TransportStatusView, transport_pause, transport_play, transport_set_bpm,
    transport_set_time_signature, transport_status, transport_stop,
};
