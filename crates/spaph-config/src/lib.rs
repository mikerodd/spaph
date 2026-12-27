//! Configuration file (`spaph.json`) and startup script handling for spaph.
//!
//! Precedence for every setting: CLI flag > config file > built-in default.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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

/// Expand a leading `~` component to the current user's home directory.
///
/// `~user/...` is left unchanged, and the original path is returned if the home
/// directory cannot be determined.
pub fn expand_home(path: &Path) -> PathBuf {
    expand_home_with(path, home_dir())
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    home.map(PathBuf::from)
}

fn expand_home_with(path: &Path, home: Option<PathBuf>) -> PathBuf {
    let Ok(rest) = path.strip_prefix("~") else {
        return path.to_path_buf();
    };
    let Some(home) = home else {
        return path.to_path_buf();
    };
    if rest.as_os_str().is_empty() {
        home
    } else {
        home.join(rest)
    }
}

/// Resolve the backing-track folder.
/// Like `resolve_script` (and the scan dirs, which anchor to the startup working
/// directory): a relative path is first tried against the current directory
/// (the executable's directory after the startup chdir, so a `playalong` folder
/// next to the binary is found), then against the config file's folder.
pub fn resolve_backing_dir(cfg: &Config, config_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = expand_home(cfg.backing_dir.as_ref()?);
    if dir.is_absolute() {
        return Some(dir);
    }
    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd.join(&dir);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    Some(match config_dir {
        Some(base) => base.join(dir),
        None => dir,
    })
}

/// Resolve the script path: relative paths are taken from the config file's folder.
pub fn resolve_script(cfg: &Config, config_dir: Option<&Path>) -> Option<PathBuf> {
    let script = cfg.script.as_ref()?;
    if script.is_absolute() {
        return Some(script.clone());
    }
    // Prefer the current working directory (the executable's directory after startup chdir),
    // so scripts placed next to the binary are found; fall back to the config directory for
    // backwards compatibility with scripts stored alongside spaph.json.
    // Prefer the startup anchor (WORKING_DIR) if available, otherwise CWD.
    let anchor = std::env::current_dir().ok();
    if let Some(cwd) = anchor {
        let candidate = cwd.join(script);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    Some(match config_dir {
        Some(dir) => dir.join(script),
        None => script.clone(),
    })
}

/// One command read from a script, with its 1-based line number.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptLine {
    pub line: usize,
    pub command: String,
}

/// Split a script into commands. Blank lines and lines starting with `#` are skipped.
pub fn parse_script(text: &str) -> Vec<ScriptLine> {
    text.lines()
        .enumerate()
        .filter_map(|(i, raw)| {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                None
            } else {
                Some(ScriptLine {
                    line: i + 1,
                    command: trimmed.to_string(),
                })
            }
        })
        .collect()
}

/// A parameter declared by a script with a `# spaph: param` header.
#[derive(Debug, Clone, PartialEq)]
pub struct ParamDecl {
    pub name: String,
    /// `None` for a required parameter; `Some(value)` for an optional one (empty when `name=`).
    pub default: Option<String>,
}

/// How a script is meant to be used. The set is open: unknown kinds are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptKind {
    Rig,
    Session,
    Startup,
    Other(String),
}

impl ScriptKind {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "rig" => Self::Rig,
            "session" => Self::Session,
            "startup" => Self::Startup,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Rig => "rig",
            Self::Session => "session",
            Self::Startup => "startup",
            Self::Other(name) => name,
        }
    }
}

/// Metadata declared by a script with `# spaph:` headers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptMeta {
    pub kind: Option<ScriptKind>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub params: Vec<ParamDecl>,
}

/// Parameter values, by name. Used both for the values a caller passes and the bound values.
pub type ParamValues = BTreeMap<String, String>;

fn is_param_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Read the `# spaph:` metadata of a script.
///
/// Parameters use `# spaph: param name` (required), `# spaph: param name=`
/// (optional, empty when not given) or `# spaph: param name=value` (optional,
/// `value` when not given). `kind`, `name` and `description` are single-valued.
pub fn parse_script_meta(text: &str) -> Result<ScriptMeta, String> {
    let mut meta = ScriptMeta::default();
    for (i, raw) in text.lines().enumerate() {
        let Some(rest) = raw.trim().strip_prefix('#') else {
            continue;
        };
        let Some(spec) = rest.trim_start().strip_prefix("spaph:") else {
            continue;
        };
        let spec = spec.trim();
        let err = |msg: String| format!("line {}: {}", i + 1, msg);
        if spec.is_empty() {
            return Err(err("'# spaph:' needs a key".into()));
        }
        // The key ends at the first `=` or whitespace; the rest is the value.
        let (key, value) = match spec.find(|c: char| c == '=' || c.is_whitespace()) {
            Some(i) => {
                let key = spec[..i].trim();
                let rest = spec[i..].trim_start();
                let rest = rest.strip_prefix('=').map(str::trim_start).unwrap_or(rest);
                (key, (!rest.is_empty()).then_some(rest))
            }
            None => (spec, None),
        };
        match key {
            "kind" => {
                let value = value.ok_or_else(|| err("'# spaph: kind' needs a value".into()))?;
                if value.is_empty() {
                    return Err(err("'# spaph: kind' needs a value".into()));
                }
                if meta.kind.is_some() {
                    return Err(err("script kind declared twice".into()));
                }
                meta.kind = Some(ScriptKind::parse(value));
            }
            "name" => {
                let value = value.ok_or_else(|| err("'# spaph: name' needs a value".into()))?;
                if meta.name.replace(value.to_string()).is_some() {
                    return Err(err("script name declared twice".into()));
                }
            }
            "description" => {
                let value =
                    value.ok_or_else(|| err("'# spaph: description' needs a value".into()))?;
                if meta.description.replace(value.to_string()).is_some() {
                    return Err(err("script description declared twice".into()));
                }
            }
            "param" => {
                let spec = value.ok_or_else(|| err("'# spaph: param' needs a name".into()))?;
                let (name, default) = match spec.split_once('=') {
                    Some((name, default)) => (name.trim(), Some(default.trim().to_string())),
                    None => (spec, None),
                };
                if !is_param_name(name) {
                    return Err(err(format!("invalid parameter name '{}'", name)));
                }
                if meta.params.iter().any(|d| d.name == name) {
                    return Err(err(format!("parameter '{}' declared twice", name)));
                }
                meta.params.push(ParamDecl {
                    name: name.to_string(),
                    default,
                });
            }
            other => return Err(err(format!("unknown script metadata '{}'", other))),
        }
    }
    Ok(meta)
}

/// Read the `name=value` arguments of a `load` call (already split into tokens).
pub fn parse_param_args(tokens: &[String]) -> Result<ParamValues, String> {
    let mut out = ParamValues::new();
    for token in tokens {
        let (name, value) = token
            .split_once('=')
            .ok_or_else(|| format!("expected name=value, got '{}'", token))?;
        if !is_param_name(name) {
            return Err(format!("invalid parameter name '{}'", name));
        }
        if out.insert(name.to_string(), value.to_string()).is_some() {
            return Err(format!("parameter '{}' given twice", name));
        }
    }
    Ok(out)
}

/// Check the caller's values against the declarations and fill in defaults.
pub fn bind_params(decls: &[ParamDecl], given: &ParamValues) -> Result<ParamValues, String> {
    if decls.is_empty() && !given.is_empty() {
        return Err("this script takes no parameters".into());
    }
    if let Some(name) = given.keys().find(|k| !decls.iter().any(|d| &d.name == *k)) {
        return Err(format!("unknown parameter '{}'", name));
    }
    let mut bound = ParamValues::new();
    for decl in decls {
        let value = match (given.get(&decl.name), &decl.default) {
            (Some(v), _) => v.clone(),
            (None, Some(default)) => default.clone(),
            (None, None) => return Err(format!("missing required parameter '{}'", decl.name)),
        };
        bound.insert(decl.name.clone(), value);
    }
    Ok(bound)
}

/// Quote a value so it stays one argument after `split_args`. Values without spaces or
/// quotes are left bare; an empty value becomes nothing at all.
fn quote_value(value: &str) -> Result<String, String> {
    if !value
        .chars()
        .any(|c| c.is_whitespace() || c == '\'' || c == '"')
    {
        Ok(value.to_string())
    } else if !value.contains('\'') {
        Ok(format!("'{}'", value))
    } else if !value.contains('"') {
        Ok(format!("\"{}\"", value))
    } else {
        Err(format!("value '{}' contains both ' and \" quotes", value))
    }
}

/// Replace each `$name` in a script line with its bound value. A name ends at the first
/// character that is not a letter, digit or `_`. A `$name` that is not declared is an error.
pub fn substitute_params(line: &str, values: &ParamValues) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = line;
    while let Some(pos) = rest.find('$') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        let name = &after[..len];
        if !is_param_name(name) {
            out.push('$');
            rest = after;
            continue;
        }
        let value = values
            .get(name)
            .ok_or_else(|| format!("unknown parameter '${}'", name))?;
        out.push_str(&quote_value(value)?);
        rest = &after[len..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Commands of a script with its parameters bound. A script without `# spaph: param` headers is
/// returned unchanged, and takes no parameters. All `$name` references are checked before
/// any command is returned, so a bad call fails before the script runs.
pub fn bind_script(text: &str, given: &ParamValues) -> Result<Vec<ScriptLine>, String> {
    let decls = parse_script_meta(text)?.params;
    let mut lines = parse_script(text);
    if decls.is_empty() {
        bind_params(&decls, given)?;
        return Ok(lines);
    }
    let values = bind_params(&decls, given)?;
    for line in lines.iter_mut() {
        line.command = substitute_params(&line.command, &values)
            .map_err(|e| format!("line {}: {}", line.line, e))?;
    }
    Ok(lines)
}

pub fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    // Quotes may be " or '; a quote is closed only by the same character that opened it,
    // so the other kind can appear inside (e.g. "it's here").
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin() -> PathBuf {
        PathBuf::from("spaph.json")
    }

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("spaph_cfg_{}_{}", name, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_full_config() {
        let text = r#"{
            "audio": { "sample_rate": 48000, "buffer_size": 256, "device_index": 1 },
            "osc": { "port": 9100 },
            "log_level": "debug",
            "script": "startup.spaph"
        }"#;
        let cfg = parse_config(text, &origin()).unwrap();
        assert_eq!(cfg.audio.sample_rate, Some(48000));
        assert_eq!(cfg.audio.buffer_size, Some(256));
        assert_eq!(cfg.audio.device_index, Some(1));
        assert_eq!(cfg.osc.port, Some(9100));
        assert_eq!(cfg.log_level.as_deref(), Some("debug"));
        assert_eq!(cfg.script, Some(PathBuf::from("startup.spaph")));
    }

    #[test]
    fn partial_config_leaves_other_fields_unset() {
        let cfg = parse_config(r#"{ "osc": { "port": 9001 } }"#, &origin()).unwrap();
        assert_eq!(cfg.osc.port, Some(9001));
        assert_eq!(cfg.audio, AudioSettings::default());
        assert_eq!(cfg.log_level, None);
        assert_eq!(cfg.script, None);
    }

    #[test]
    fn empty_object_is_valid() {
        assert_eq!(parse_config("{}", &origin()).unwrap(), Config::default());
    }

    #[test]
    fn unknown_key_is_rejected() {
        let err = parse_config(r#"{ "audio": { "sample_rat": 48000 } }"#, &origin()).unwrap_err();
        assert!(err.to_string().contains("unknown field"), "{err}");
    }

    #[test]
    fn invalid_json_reports_position() {
        let err = parse_config("{\n  \"osc\": ,\n}", &origin()).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("spaph.json"), "{msg}");
        assert!(msg.contains("line 2"), "{msg}");
    }

    #[test]
    fn invalid_log_level_is_rejected() {
        let err = parse_config(r#"{ "log_level": "verbose" }"#, &origin()).unwrap_err();
        assert!(err.to_string().contains("verbose"), "{err}");
    }

    #[test]
    fn missing_file_error_names_the_path() {
        let err = load_config(Path::new("/definitely/not/here/spaph.json")).unwrap_err();
        assert!(
            err.to_string().contains("/definitely/not/here/spaph.json"),
            "{err}"
        );
    }

    #[test]
    fn script_cli_overrides_file() {
        let mut cfg = parse_config(r#"{ "script": "config.spaph" }"#, &origin()).unwrap();
        let o = Overrides {
            script: Some(PathBuf::from("gig.spaph")),
            ..Default::default()
        };
        apply_overrides(&mut cfg, &o).unwrap();
        assert_eq!(cfg.script, Some(PathBuf::from("gig.spaph")));
    }

    #[test]
    fn audio_backend_is_read_from_file() {
        let cfg = parse_config(r#"{ "audio": { "backend": "asio" } }"#, &origin()).unwrap();
        assert_eq!(cfg.audio.backend.as_deref(), Some("asio"));
    }

    #[test]
    fn audio_backend_cli_overrides_file() {
        let mut cfg = parse_config(r#"{ "audio": { "backend": "wasapi" } }"#, &origin()).unwrap();
        let o = Overrides {
            backend: Some("asio".into()),
            ..Default::default()
        };
        apply_overrides(&mut cfg, &o).unwrap();
        assert_eq!(cfg.audio.backend.as_deref(), Some("asio"));
    }

    #[test]
    fn audio_backend_unset_stays_none() {
        let cfg = parse_config("{}", &origin()).unwrap();
        assert_eq!(cfg.audio.backend, None);
    }

    #[test]
    fn midi_virtual_count_is_read_from_file() {
        let cfg = parse_config(r#"{ "midi": { "virtual_count": 3 } }"#, &origin()).unwrap();
        assert_eq!(cfg.midi.virtual_count, Some(3));
        assert_eq!(virtual_midi_count(&cfg), 3);
    }

    #[test]
    fn midi_virtual_count_defaults_to_one() {
        let cfg = parse_config("{}", &origin()).unwrap();
        assert_eq!(cfg.midi.virtual_count, None);
        assert_eq!(virtual_midi_count(&cfg), DEFAULT_VIRTUAL_MIDI_COUNT);
        assert_eq!(DEFAULT_VIRTUAL_MIDI_COUNT, 1);
    }

    #[test]
    fn midi_virtual_count_cli_overrides_file() {
        let mut cfg = parse_config(r#"{ "midi": { "virtual_count": 3 } }"#, &origin()).unwrap();
        let o = Overrides {
            midi_virtual_count: Some(2),
            ..Default::default()
        };
        apply_overrides(&mut cfg, &o).unwrap();
        assert_eq!(virtual_midi_count(&cfg), 2);
    }

    #[test]
    fn midi_virtual_count_zero_is_kept() {
        let cfg = parse_config(r#"{ "midi": { "virtual_count": 0 } }"#, &origin()).unwrap();
        assert_eq!(virtual_midi_count(&cfg), 0);
    }

    #[test]
    fn midi_unknown_key_is_rejected() {
        let err = parse_config(r#"{ "midi": { "virtual_counts": 3 } }"#, &origin()).unwrap_err();
        assert!(err.to_string().contains("unknown field"), "{err}");
    }

    #[test]
    fn cli_overrides_win_over_file() {
        let mut cfg = parse_config(
            r#"{ "audio": { "sample_rate": 44100, "buffer_size": 512 }, "osc": { "port": 9000 }, "log_level": "info" }"#,
            &origin(),
        )
        .unwrap();
        let o = Overrides {
            sample_rate: Some(48000),
            osc_port: Some(9500),
            log_level: Some("trace".into()),
            ..Default::default()
        };
        apply_overrides(&mut cfg, &o).unwrap();
        assert_eq!(cfg.audio.sample_rate, Some(48000)); // overridden
        assert_eq!(cfg.audio.buffer_size, Some(512)); // kept from file
        assert_eq!(cfg.osc.port, Some(9500));
        assert_eq!(cfg.log_level.as_deref(), Some("trace"));
    }

    #[test]
    fn no_overrides_keeps_file_values() {
        let mut cfg = parse_config(r#"{ "osc": { "port": 9100 } }"#, &origin()).unwrap();
        let before = cfg.clone();
        apply_overrides(&mut cfg, &Overrides::default()).unwrap();
        assert_eq!(cfg, before);
    }

    #[test]
    fn invalid_override_log_level_is_rejected() {
        let mut cfg = Config::default();
        let o = Overrides {
            log_level: Some("loud".into()),
            ..Default::default()
        };
        assert!(apply_overrides(&mut cfg, &o).is_err());
    }

    #[test]
    fn script_parser_skips_blanks_and_comments_and_keeps_order() {
        let text = "# setup\n\nload '/a b.so'\n   \n  # note\nlist plugins\n";
        let lines = parse_script(text);
        assert_eq!(
            lines,
            vec![
                ScriptLine {
                    line: 3,
                    command: "load '/a b.so'".into()
                },
                ScriptLine {
                    line: 6,
                    command: "list plugins".into()
                },
            ]
        );
    }

    #[test]
    fn script_lines_are_trimmed() {
        let lines = parse_script("   volume 1 0.5   \n");
        assert_eq!(lines[0].command, "volume 1 0.5");
    }

    #[test]
    fn script_path_relative_to_config_dir() {
        let cfg = Config {
            script: Some(PathBuf::from("startup.spaph")),
            ..Default::default()
        };
        let dir = PathBuf::from("/home/u/rig");
        assert_eq!(
            resolve_script(&cfg, Some(&dir)),
            Some(PathBuf::from("/home/u/rig/startup.spaph"))
        );
    }

    #[test]
    fn script_absolute_path_unchanged() {
        let cfg = Config {
            script: Some(PathBuf::from("/etc/spaph/s.spaph")),
            ..Default::default()
        };
        assert_eq!(
            resolve_script(&cfg, Some(Path::new("/home/u/rig"))),
            Some(PathBuf::from("/etc/spaph/s.spaph"))
        );
    }

    #[test]
    fn leading_tilde_expands_to_home() {
        let home = PathBuf::from("/home/u");
        assert_eq!(expand_home_with(Path::new("~"), Some(home.clone())), home);
        assert_eq!(
            expand_home_with(Path::new("~/.vst3"), Some(home.clone())),
            home.join(".vst3")
        );
    }

    #[test]
    fn home_expansion_leaves_other_paths_unchanged() {
        let home = Some(PathBuf::from("/home/u"));
        assert_eq!(
            expand_home_with(Path::new("/usr/lib/vst3"), home.clone()),
            PathBuf::from("/usr/lib/vst3")
        );
        assert_eq!(
            expand_home_with(Path::new("~other/.vst3"), home.clone()),
            PathBuf::from("~other/.vst3")
        );
        assert_eq!(
            expand_home_with(Path::new("~/.vst3"), None),
            PathBuf::from("~/.vst3")
        );
    }

    #[test]
    fn no_script_configured() {
        assert_eq!(resolve_script(&Config::default(), None), None);
    }

    #[test]
    fn backing_dir_relative_to_config_dir() {
        let cfg = Config {
            backing_dir: Some(PathBuf::from("no-such-playalong-dir")),
            ..Default::default()
        };
        let dir = PathBuf::from("/home/u/rig");
        assert_eq!(
            resolve_backing_dir(&cfg, Some(&dir)),
            Some(PathBuf::from("/home/u/rig/no-such-playalong-dir"))
        );
    }

    #[test]
    fn backing_dir_absolute_path_unchanged_and_none() {
        let cfg = Config {
            backing_dir: Some(PathBuf::from("/music/playalong")),
            ..Default::default()
        };
        assert_eq!(
            resolve_backing_dir(&cfg, Some(Path::new("/home/u/rig"))),
            Some(PathBuf::from("/music/playalong"))
        );
        assert_eq!(resolve_backing_dir(&Config::default(), None), None);
    }

    #[test]
    fn default_config_found_only_when_present() {
        let dir = tmp_dir("found");
        let config_dir = dir.join(CONFIG_DIR_NAME);
        let config_path = config_dir.join(DEFAULT_CONFIG_NAME);
        let _ = std::fs::remove_dir_all(&config_dir);
        assert_eq!(find_default_config(&dir), None);
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(&config_path, "{}").unwrap();
        assert_eq!(find_default_config(&dir), Some(config_path));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn params_of(text: &str) -> Result<Vec<ParamDecl>, String> {
        parse_script_meta(text).map(|meta| meta.params)
    }

    fn params(pairs: &[(&str, &str)]) -> ParamValues {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn param_headers_read_required_and_optional() {
        let text = "# spaph: param alias\n# spaph: param device=\n# spaph: param midi=3\nplugin load x as $alias\n";
        let decls = params_of(text).unwrap();
        assert_eq!(
            decls,
            vec![
                ParamDecl {
                    name: "alias".into(),
                    default: None
                },
                ParamDecl {
                    name: "device".into(),
                    default: Some(String::new())
                },
                ParamDecl {
                    name: "midi".into(),
                    default: Some("3".into())
                },
            ]
        );
    }

    #[test]
    fn param_header_ignores_spaces_around_equals() {
        let decls =
            params_of("# spaph: param plugin_name= amsynth\n# spaph: param midi =  2\n").unwrap();
        assert_eq!(
            decls,
            vec![
                ParamDecl {
                    name: "plugin_name".into(),
                    default: Some("amsynth".into())
                },
                ParamDecl {
                    name: "midi".into(),
                    default: Some("2".into())
                },
            ]
        );
    }

    #[test]
    fn param_header_needs_a_name() {
        assert!(
            params_of("# spaph: param\n")
                .unwrap_err()
                .contains("needs a name")
        );
        assert!(
            params_of("# spaph: param 1x\n")
                .unwrap_err()
                .contains("invalid parameter name")
        );
        assert!(
            params_of("# spaph: param a b\n")
                .unwrap_err()
                .contains("invalid parameter name")
        );
    }

    #[test]
    fn param_header_declared_twice_is_rejected() {
        let err = params_of("# spaph: param a\n# spaph: param a=\n").unwrap_err();
        assert!(err.contains("declared twice"), "{err}");
    }

    #[test]
    fn plain_comments_are_not_metadata() {
        assert_eq!(
            params_of("# parameters are cool\n# note\n").unwrap(),
            vec![]
        );
    }

    #[test]
    fn param_args_split_on_first_equals() {
        let tokens = vec![
            "alias=strum2".to_string(),
            "device=Scarlett Solo".to_string(),
            "x=a=b".to_string(),
        ];
        assert_eq!(
            parse_param_args(&tokens).unwrap(),
            params(&[
                ("alias", "strum2"),
                ("device", "Scarlett Solo"),
                ("x", "a=b")
            ])
        );
    }

    #[test]
    fn param_args_must_be_named() {
        let err = parse_param_args(&["strum2".to_string()]).unwrap_err();
        assert!(err.contains("expected name=value"), "{err}");
        let err = parse_param_args(&["1x=2".to_string()]).unwrap_err();
        assert!(err.contains("invalid parameter name"), "{err}");
    }

    #[test]
    fn param_args_given_twice_is_rejected() {
        let tokens = vec!["a=1".to_string(), "a=2".to_string()];
        assert!(
            parse_param_args(&tokens)
                .unwrap_err()
                .contains("given twice")
        );
    }

    #[test]
    fn bind_requires_required_params() {
        let decls = params_of("# spaph: param alias\n").unwrap();
        let err = bind_params(&decls, &ParamValues::new()).unwrap_err();
        assert!(err.contains("missing required parameter 'alias'"), "{err}");
    }

    #[test]
    fn bind_fills_defaults() {
        let decls = params_of("# spaph: param a\n# spaph: param b=\n# spaph: param c=7\n").unwrap();
        let bound = bind_params(&decls, &params(&[("a", "1")])).unwrap();
        assert_eq!(bound, params(&[("a", "1"), ("b", ""), ("c", "7")]));
    }

    #[test]
    fn bind_rejects_undeclared_param() {
        let decls = params_of("# spaph: param a\n").unwrap();
        let err = bind_params(&decls, &params(&[("a", "1"), ("typo", "2")])).unwrap_err();
        assert!(err.contains("unknown parameter 'typo'"), "{err}");
    }

    #[test]
    fn bind_rejects_params_for_script_without_headers() {
        let err = bind_params(&[], &params(&[("a", "1")])).unwrap_err();
        assert!(err.contains("takes no parameters"), "{err}");
    }

    #[test]
    fn substitute_replaces_names() {
        let values = params(&[("alias", "strum2"), ("midi", "2")]);
        assert_eq!(
            substitute_params("midi connect midi1 $alias $midi", &values).unwrap(),
            "midi connect midi1 strum2 2"
        );
    }

    #[test]
    fn substitute_empty_value_disappears() {
        let values = params(&[("midi", "")]);
        assert_eq!(
            substitute_params("midi connect midi1 strum $midi", &values).unwrap(),
            "midi connect midi1 strum "
        );
        let tokens = split_args_for_test(
            &substitute_params("midi connect midi1 strum $midi", &values).unwrap(),
        );
        assert_eq!(tokens, vec!["midi", "connect", "midi1", "strum"]);
    }

    #[test]
    fn substitute_quotes_values_with_spaces() {
        let values = params(&[("device", "Scarlett Solo USB")]);
        let line = substitute_params("audio connect strum $device", &values).unwrap();
        assert_eq!(line, "audio connect strum 'Scarlett Solo USB'");
    }

    #[test]
    fn substitute_uses_double_quotes_when_value_has_single_quote() {
        let values = params(&[("name", "it's a synth")]);
        let line = substitute_params("plugin load x as $name", &values).unwrap();
        assert_eq!(line, "plugin load x as \"it's a synth\"");
    }

    #[test]
    fn substitute_rejects_value_with_both_quote_kinds() {
        let values = params(&[("name", "it's \"x\"")]);
        assert!(substitute_params("plugin load x as $name", &values).is_err());
    }

    #[test]
    fn substitute_rejects_undeclared_name() {
        let err = substitute_params("midi connect midi1 $nope", &ParamValues::new()).unwrap_err();
        assert!(err.contains("unknown parameter '$nope'"), "{err}");
    }

    #[test]
    fn substitute_leaves_lone_dollar_alone() {
        assert_eq!(
            substitute_params("cost $ 5 $1", &ParamValues::new()).unwrap(),
            "cost $ 5 $1"
        );
    }

    #[test]
    fn bind_script_without_headers_is_unchanged() {
        let lines = bind_script("master $x\n", &ParamValues::new()).unwrap();
        assert_eq!(
            lines,
            vec![ScriptLine {
                line: 1,
                command: "master $x".into()
            }]
        );
    }

    #[test]
    fn bind_script_substitutes_each_line() {
        let text = "# spaph: param level\n\nmaster $level\n";
        let lines = bind_script(text, &params(&[("level", "0.5")])).unwrap();
        assert_eq!(
            lines,
            vec![ScriptLine {
                line: 3,
                command: "master 0.5".into()
            }]
        );
    }

    #[test]
    fn bind_script_reports_undeclared_reference_with_line() {
        let text = "# spaph: param a\nmaster $a\nmaster $b\n";
        let err = bind_script(text, &params(&[("a", "1")])).unwrap_err();
        assert!(err.starts_with("line 3:"), "{err}");
        assert!(err.contains("unknown parameter '$b'"), "{err}");
    }

    /// Whitespace split, enough for lines without quotes.
    fn split_args_for_test(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn load_config_reads_file() {
        let dir = tmp_dir("load");
        let path = dir.join("c.json");
        std::fs::write(&path, r#"{ "osc": { "port": 9200 } }"#).unwrap();
        assert_eq!(load_config(&path).unwrap().osc.port, Some(9200));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn script_and_scene_dirs_roundtrip() {
        let dir = tmp_dir("content_dirs");
        let path = dir.join("c.json");
        std::fs::write(
            &path,
            r#"{ "script_dirs": ["scripts", "scenes"], "scene_dirs": ["scenes"], "preset_dirs": ["presets"] }"#,
        )
        .unwrap();
        let cfg = load_config(&path).unwrap();
        assert_eq!(
            cfg.script_dirs,
            vec![PathBuf::from("scripts"), PathBuf::from("scenes")]
        );
        assert_eq!(cfg.scene_dirs, vec![PathBuf::from("scenes")]);
        assert_eq!(cfg.preset_dirs, vec![PathBuf::from("presets")]);
    }

    #[test]
    fn vnc_port_defaults_and_parses() {
        let dir = tmp_dir("vnc_port");
        let path = dir.join("c.json");
        std::fs::write(&path, r#"{}"#).unwrap();
        let cfg = load_config(&path).unwrap();
        assert_eq!(cfg.vnc_port, None);
        assert_eq!(vnc_port(&cfg), DEFAULT_VNC_PORT);
        assert_eq!(DEFAULT_VNC_PORT, 5900);

        std::fs::write(&path, r#"{ "vnc_port": 5910 }"#).unwrap();
        let cfg = load_config(&path).unwrap();
        assert_eq!(cfg.vnc_port, Some(5910));
        assert_eq!(vnc_port(&cfg), 5910);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugin_dirs_roundtrip() {
        let dir = tmp_dir("plugin_dirs");
        let path = dir.join("c.json");
        std::fs::write(
            &path,
            r#"{ "plugin_dirs": ["/usr/lib/vst3", "/opt/plugins"] }"#,
        )
        .unwrap();
        let cfg = load_config(&path).unwrap();
        assert_eq!(
            cfg.plugin_dirs,
            vec![
                PathBuf::from("/usr/lib/vst3"),
                PathBuf::from("/opt/plugins")
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_dir_roundtrip() {
        let dir = tmp_dir("web_dir");
        let path = dir.join("c.json");
        std::fs::write(&path, r#"{ "web_dir": "../web" }"#).unwrap();
        let cfg = load_config(&path).unwrap();
        assert_eq!(cfg.web_dir, Some(PathBuf::from("../web")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_simple() {
        assert_eq!(split_args("help"), vec!["help".to_string()]);
    }
    #[test]
    fn split_quoted_path_with_spaces() {
        assert_eq!(
            split_args("plugin load \"/usr/lib/vst3/Surge XT.vst3\""),
            vec![
                "plugin".to_string(),
                "load".to_string(),
                "/usr/lib/vst3/Surge XT.vst3".to_string()
            ]
        );
    }
    #[test]
    fn split_single_quoted_path_with_spaces() {
        assert_eq!(
            split_args("plugin load '/usr/lib/vst3/Surge XT.vst3'"),
            vec![
                "plugin".to_string(),
                "load".to_string(),
                "/usr/lib/vst3/Surge XT.vst3".to_string()
            ]
        );
    }
    #[test]
    fn split_apostrophe_inside_double_quotes() {
        assert_eq!(
            split_args("plugin load \"it's here\""),
            vec![
                "plugin".to_string(),
                "load".to_string(),
                "it's here".to_string()
            ]
        );
    }
    #[test]
    fn split_empty() {
        assert!(split_args("   ").is_empty());
    }

    #[test]
    fn metadata_reads_kind_name_and_description() {
        let meta = parse_script_meta(
            "# spaph: kind=rig\n# spaph: name=Home\n# spaph: description=Studio keyboards\n",
        )
        .unwrap();
        assert_eq!(meta.kind, Some(ScriptKind::Rig));
        assert_eq!(meta.name.as_deref(), Some("Home"));
        assert_eq!(meta.description.as_deref(), Some("Studio keyboards"));
        assert!(meta.params.is_empty());
    }

    #[test]
    fn metadata_kind_is_open_ended() {
        let meta = parse_script_meta("# spaph: kind=lighting\n").unwrap();
        assert_eq!(meta.kind, Some(ScriptKind::Other("lighting".into())));
        assert_eq!(meta.kind.unwrap().as_str(), "lighting");
    }

    #[test]
    fn metadata_unknown_key_is_rejected() {
        let err = parse_script_meta("# spaph: colour=red\n").unwrap_err();
        assert!(err.contains("unknown script metadata 'colour'"), "{err}");
    }

    #[test]
    fn metadata_duplicate_keys_are_rejected() {
        let err = parse_script_meta("# spaph: kind=rig\n# spaph: kind=session\n").unwrap_err();
        assert!(err.contains("kind declared twice"), "{err}");
        let err = parse_script_meta("# spaph: name=A\n# spaph: name=B\n").unwrap_err();
        assert!(err.contains("name declared twice"), "{err}");
    }

    #[test]
    fn metadata_needs_a_key_and_values() {
        assert!(
            parse_script_meta("# spaph:\n")
                .unwrap_err()
                .contains("needs a key")
        );
        assert!(
            parse_script_meta("# spaph: kind\n")
                .unwrap_err()
                .contains("needs a value")
        );
        assert!(
            parse_script_meta("# spaph: kind=\n")
                .unwrap_err()
                .contains("needs a value")
        );
    }

    #[test]
    fn old_param_header_is_ignored() {
        assert!(parse_script_meta("# param a\n").unwrap().params.is_empty());
    }
}
