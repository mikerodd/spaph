//! Shared application service entry points for the console prompt, OSC server,
//! scripts, and the web API.
//!
//! Front-ends depend on these library services rather than reaching into command
//! handlers or owning copies of process state.

pub(crate) use crate::dispatch::run_line;

#[cfg(feature = "web")]
pub(crate) use crate::app::{config, config_dir, exe_dir};
#[cfg(feature = "web")]
pub(crate) use crate::audio::resolve_device_arg;
#[cfg(feature = "web")]
pub(crate) use crate::catalog::{
    find_index_entry_by_web_id, load_favorites, read_plugin_index, save_config_defaults,
    save_favorites, web_plugin_id,
};
#[cfg(feature = "web")]
pub(crate) use crate::console::run_on_console_thread;
#[cfg(feature = "web")]
pub(crate) use crate::midi::{midi_router, note_name};
#[cfg(feature = "web")]
pub(crate) use crate::plugin::{load_plugin, unload_plugin};
#[cfg(feature = "web")]
pub(crate) use crate::state::manager;
