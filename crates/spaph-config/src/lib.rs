//! Configuration file (`spaph.json`) and startup script handling for spaph.
//!
//! Precedence for every setting: CLI flag > config file > built-in default.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod paths;
mod script;

pub use paths::{expand_home, resolve_backing_dir, resolve_script, resolve_working_path};
pub use script::{
    ParamDecl, ParamValues, ScriptKind, ScriptLine, ScriptMeta, bind_params, bind_script,
    parse_param_args, parse_script, parse_script_meta, split_args, substitute_params,
};

#[cfg(test)]
mod tests;

/// Name of the configuration file loaded automatically from the `config/` directory.
pub const DEFAULT_CONFIG_NAME: &str = "spaph.json";

/// Subdirectory, next to the executable or working directory, holding the configuration file.
pub const CONFIG_DIR_NAME: &str = "config";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read config file {}: {}", .path.display(), .source)]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid config file {}: {}", .path.display(), .message)]
    Parse { path: PathBuf, message: String },
    #[error("invalid log_level '{0}' (expected one of: none, error, warn, info, debug, trace)")]
    InvalidLogLevel(String),
}

/// Audio settings. `None` means "not set": the built-in default applies.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AudioSettings {
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
    pub device_index: Option<usize>,
    /// Audio host backend, e.g. "wasapi" or "asio" (case-insensitive). `None` = system default.
    pub backend: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OscSettings {
    pub port: Option<u16>,
}

/// MIDI settings. `None` means "not set": the built-in default applies.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MidiSettings {
    /// Number of virtual MIDI devices (`midi1`..`midiN`) created at startup.
    /// `None` = [`DEFAULT_VIRTUAL_MIDI_COUNT`].
    pub virtual_count: Option<usize>,
}

/// Number of virtual MIDI devices when neither the CLI flag nor the config file sets one.
pub const DEFAULT_VIRTUAL_MIDI_COUNT: usize = 1;

/// Effective number of virtual MIDI devices: config value (after CLI overrides),
/// or the built-in default when unset.
pub fn virtual_midi_count(cfg: &Config) -> usize {
    cfg.midi.virtual_count.unwrap_or(DEFAULT_VIRTUAL_MIDI_COUNT)
}

/// Port of the VNC server on this host, proxied loopback-only by the
/// Engines web view. `None` = [`DEFAULT_VNC_PORT`].
pub const DEFAULT_VNC_PORT: u16 = 5900;

/// Effective VNC port: config value or the built-in default when unset.
pub fn vnc_port(cfg: &Config) -> u16 {
    cfg.vnc_port.unwrap_or(DEFAULT_VNC_PORT)
}

/// Parsed `spaph.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    pub audio: AudioSettings,
    pub osc: OscSettings,
    pub midi: MidiSettings,
    pub log_level: Option<String>,
    /// Path to a script of CLI commands run at startup. Relative paths are
    /// resolved against the working directory, then the config file's folder.
    pub script: Option<PathBuf>,
    /// Folder holding backing tracks for `backing load` (relative to the config file).
    pub backing_dir: Option<PathBuf>,
    /// Folder containing the web client files (relative to the config file).
    pub web_dir: Option<PathBuf>,
    /// Working directory for resolving relative paths in scripts, sessions, and scenes.
    /// When set, spaph changes to this directory at startup so all relative paths
    /// are anchored here instead of the executable's directory.
    pub working_dir: Option<PathBuf>,
    /// Directories scanned for plugins (VST2/VST3/LV2).
    #[serde(default)]
    pub plugin_dirs: Vec<PathBuf>,
    /// Directories scanned for script files (`*.spaph`), grouped by `# spaph: kind`.
    #[serde(default)]
    pub script_dirs: Vec<PathBuf>,
    /// Directories scanned for scene manifests (`*.scene.json`).
    #[serde(default)]
    pub scene_dirs: Vec<PathBuf>,
    /// Directories holding saved preset files (`.fxp`, `.fxb`, `.vstpreset`).
    #[serde(default)]
    pub preset_dirs: Vec<PathBuf>,
    /// Port of the VNC server running on this host, proxied by the Engines
    /// web view (loopback only). `None` = [`DEFAULT_VNC_PORT`].
    #[serde(default)]
    pub vnc_port: Option<u16>,
    /// Default audio output applied on plugin load.
    #[serde(default)]
    pub defaults: Defaults,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Defaults {
    pub audio_output: Option<String>,
}

/// Values given on the command line; `Some` overrides the config file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides {
    pub sample_rate: Option<u32>,
    pub buffer_size: Option<u32>,
    pub device_index: Option<usize>,
    pub backend: Option<String>,
    pub log_level: Option<String>,
    pub osc_port: Option<u16>,
    pub midi_virtual_count: Option<usize>,
    pub working_dir: Option<PathBuf>,
    pub script: Option<PathBuf>,
}

const LOG_LEVELS: [&str; 6] = ["none", "error", "warn", "info", "debug", "trace"];

fn validate_log_level(level: &str) -> Result<(), ConfigError> {
    if LOG_LEVELS.contains(&level) {
        Ok(())
    } else {
        Err(ConfigError::InvalidLogLevel(level.to_string()))
    }
}

/// Parse configuration text. `origin` is only used in error messages.
pub fn parse_config(text: &str, origin: &Path) -> Result<Config, ConfigError> {
    let cfg: Config = serde_json::from_str(text).map_err(|e| ConfigError::Parse {
        path: origin.to_path_buf(),
        message: e.to_string(),
    })?;
    if let Some(level) = &cfg.log_level {
        validate_log_level(level)?;
    }
    Ok(cfg)
}

/// Read and parse a configuration file.
pub fn load_config(path: &Path) -> Result<Config, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let text = if text.trim().is_empty() {
        "{}"
    } else {
        text.as_str()
    };
    parse_config(text, path)
}

/// Return `<dir>/config/spaph.json` if that file exists.
pub fn find_default_config(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join(CONFIG_DIR_NAME).join(DEFAULT_CONFIG_NAME);
    candidate.is_file().then_some(candidate)
}

/// Search order: executable's own directory first (so the binary behaves the same
/// regardless of the current working directory), then the working directory.
/// The config file is always looked up under a `config/` subdirectory.
pub fn find_default_config_any() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
        && let Some(p) = find_default_config(dir)
    {
        return Some(p);
    }
    std::env::current_dir()
        .ok()
        .and_then(|d| find_default_config(&d))
}

/// Apply command-line overrides on top of the configuration.
pub fn apply_overrides(cfg: &mut Config, o: &Overrides) -> Result<(), ConfigError> {
    if let Some(v) = o.sample_rate {
        cfg.audio.sample_rate = Some(v);
    }
    if let Some(v) = o.buffer_size {
        cfg.audio.buffer_size = Some(v);
    }
    if let Some(v) = o.device_index {
        cfg.audio.device_index = Some(v);
    }
    if let Some(v) = &o.backend {
        cfg.audio.backend = Some(v.clone());
    }
    if let Some(v) = o.osc_port {
        cfg.osc.port = Some(v);
    }
    if let Some(level) = &o.log_level {
        validate_log_level(level)?;
        cfg.log_level = Some(level.clone());
    }
    if let Some(v) = o.midi_virtual_count {
        cfg.midi.virtual_count = Some(v);
    }
    if let Some(v) = &o.working_dir {
        cfg.working_dir = Some(v.clone());
    }
    if let Some(v) = &o.script {
        cfg.script = Some(v.clone());
    }
    Ok(())
}
