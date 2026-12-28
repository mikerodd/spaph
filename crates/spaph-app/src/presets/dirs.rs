//! Preset library folders: where a plugin's presets live, and how plugin identity maps to folders.

pub(super) mod identity;
pub(super) mod names;

pub(super) use identity::{plugin_and_dir, plugin_dirs};
pub use names::validate_preset_name;
pub(super) use names::{entry, entry_with_name, folder_name, preset_extension};
