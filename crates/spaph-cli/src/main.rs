#[cfg(feature = "web")]
mod web;

use clap::{Parser, ValueEnum};
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
use spaph_config::{Config, Overrides, ScriptLine};
use spaph_core::{MidiEventFilter, PluginIdentity, PluginManager};
use spaph_midi::{self, MidiEvent};
use spaph_types::{Result, SpaphError};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy)]
struct AudioDefaults {
    sample_rate: Option<u32>,
    buffer_size: Option<u32>,
    device_index: Option<usize>,
}

static AUDIO_DEFAULTS: std::sync::OnceLock<std::sync::Mutex<AudioDefaults>> =
    std::sync::OnceLock::new();

pub(crate) fn audio_defaults() -> &'static std::sync::Mutex<AudioDefaults> {
    AUDIO_DEFAULTS.get_or_init(|| {
        std::sync::Mutex::new(AudioDefaults {
            sample_rate: None,
            buffer_size: None,
            device_index: None,
        })
    })
}

/// Virtual MIDI devices (`midi1`..`midiN`): a fixed set created at startup, each
/// optionally bound to one real MIDI input port with `midi device <bus> <device>`.
/// Scripts and sessions only ever name the virtual bus; the binding is rig-level
/// state (like the current audio device) and is never written into a session.
/// Bindings survive `disconnect midi` and session/scene loads; subscriptions
/// (bus -> plugin) do not.
#[derive(Clone)]
struct VirtualMidiDevices {
    count: usize,
    /// bus name -> real port name it is currently bound to
    bindings: std::collections::HashMap<String, String>,
}

static VIRTUAL_MIDI_DEVICES: std::sync::OnceLock<std::sync::Mutex<VirtualMidiDevices>> =
    std::sync::OnceLock::new();

pub(crate) fn virtual_midi_devices() -> &'static std::sync::Mutex<VirtualMidiDevices> {
    VIRTUAL_MIDI_DEVICES.get_or_init(|| {
        std::sync::Mutex::new(VirtualMidiDevices {
            count: spaph_config::DEFAULT_VIRTUAL_MIDI_COUNT,
            bindings: std::collections::HashMap::new(),
        })
    })
}

/// Set the number of virtual MIDI devices from the startup configuration.
pub(crate) fn init_virtual_midi_devices(count: usize) {
    virtual_midi_devices().lock().unwrap().count = count;
}

/// Is `name` one of the configured virtual buses `midi1`..=`midi{count}`?
/// Strictly lowercase, no leading zeros: `midi0`, `midi01`, `MIDI1` are not buses.
fn is_virtual_midi_device(name: &str, count: usize) -> bool {
    let Some(digits) = name.strip_prefix("midi") else {
        return false;
    };
    let Ok(n) = digits.parse::<usize>() else {
        return false;
    };
    (1..=count).contains(&n) && name == format!("midi{n}")
}

fn virtual_midi_count() -> usize {
    virtual_midi_devices().lock().unwrap().count
}

/// Error message for a token that is not a configured virtual bus.
fn unknown_virtual_midi_device(name: &str) -> String {
    let count = virtual_midi_count();
    if count == 0 {
        format!("unknown virtual midi device '{name}' (no virtual midi devices configured)")
    } else if count == 1 {
        format!("unknown virtual midi device '{name}' (only 'midi1' is configured)")
    } else {
        format!("unknown virtual midi device '{name}' ('midi1'..='midi{count}' are configured)")
    }
}

/// Validate that `name` is a configured virtual bus.
fn validate_virtual_midi_device(name: &str) -> std::result::Result<(), String> {
    if is_virtual_midi_device(name, virtual_midi_count()) {
        Ok(())
    } else {
        Err(unknown_virtual_midi_device(name))
    }
}

/// The real port a virtual bus is bound to, or why it cannot be used right now.
fn virtual_midi_bound_device(name: &str) -> std::result::Result<String, String> {
    validate_virtual_midi_device(name)?;
    let devices = virtual_midi_devices().lock().unwrap();
    devices.bindings.get(name).cloned().ok_or_else(|| {
        format!(
            "virtual midi device '{name}' is not connected to a device (use: midi device {name} <device>)"
        )
    })
}

/// Resolve a `midi device` argument to a real port *name*: a numeric token is an
/// index from `midi list`; otherwise the token must match a port name exactly, or
/// as a substring of exactly one port name (case-insensitive), like `audio device`.
fn resolve_midi_device_token(token: &str, names: &[String]) -> std::result::Result<String, String> {
    if let Ok(i) = token.parse::<usize>() {
        return names
            .get(i)
            .cloned()
            .ok_or_else(|| format!("no midi input port at index {i}"));
    }
    if let Some(name) = names.iter().find(|n| *n == token) {
        return Ok(name.clone());
    }
    let needle = token.to_lowercase();
    let hits: Vec<&String> = names
        .iter()
        .filter(|n| n.to_lowercase().contains(&needle))
        .collect();
    match hits.as_slice() {
        [name] => Ok((*name).clone()),
        [] => Err(format!(
            "no midi input port matches '{token}' (available: {})",
            names.join(", ")
        )),
        _ => Err(format!(
            "midi device '{token}' matches more than one port: {}",
            hits.iter()
                .map(|n| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// Print the configured virtual buses and what each is bound to (`midi device`, `midi list`).
fn print_virtual_midi_devices() {
    let devices = virtual_midi_devices().lock().unwrap();
    println!("virtual midi devices:");
    if devices.count == 0 {
        println!("  (none configured)");
        return;
    }
    for i in 1..=devices.count {
        let name = format!("midi{i}");
        match devices.bindings.get(&name) {
            Some(device) => println!("  [{name}] \"{device}\""),
            None => println!("  [{name}] (not connected)"),
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum LogLevel {
    None,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// Command-line options. Commands are not taken here: they come from the
/// configuration file (`script`) or are typed at the prompt.
#[derive(Parser)]
#[command(name = "spaph", version, about = "Simple Portable Audio Plugins Host")]
struct Cli {
    /// Configuration file (default: <exe>/config/spaph.json, then ./config/spaph.json)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Script file to run at startup (overrides `script` in the config file)
    #[arg(long, value_name = "FILE")]
    script: Option<PathBuf>,

    /// Sample rate override (Hz)
    #[arg(long)]
    sample_rate: Option<u32>,

    /// Buffer size override (frames)
    #[arg(long)]
    buffer_size: Option<u32>,

    /// Audio output device index override
    #[arg(long)]
    audio_device: Option<usize>,

    /// Audio backend override (e.g. wasapi, asio, alsa, jack)
    #[arg(long)]
    audio_backend: Option<String>,

    /// Log level override
    #[arg(long, value_enum)]
    log_level: Option<LogLevel>,

    /// OSC port override
    #[arg(long)]
    osc_port: Option<u16>,

    /// Number of virtual MIDI devices to create at startup (`midi1`..`midiN`, default 1)
    #[arg(long)]
    midi_virtual_count: Option<usize>,

    /// Start embedded web server
    #[arg(long)]
    web: bool,

    /// Web server port
    #[arg(long, default_value = "8080")]
    web_port: u16,

    /// Load a plugin in an isolated child process and report where it fails (diagnostic)
    #[arg(long, value_name = "PLUGIN")]
    probe: Option<PathBuf>,

    /// Audio class id to load with --probe (VST3 bundles with several classes)
    #[arg(long, value_name = "CLASS_ID")]
    probe_class: Option<String>,

    /// Working directory for resolving relative paths (default: executable's directory)
    #[arg(long, value_name = "DIR")]
    working_dir: Option<PathBuf>,

    /// Initialise COM (OLE, single-threaded apartment) in the probe child before loading
    #[arg(long)]
    probe_com: bool,

    /// Internal: child side of --probe
    #[arg(long, hide = true)]
    probe_child: bool,
}

impl LogLevel {
    fn name(self) -> &'static str {
        match self {
            LogLevel::None => "none",
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
            LogLevel::Trace => "trace",
        }
    }
}

/// True while a script line is being executed (see `run_script`).
static IN_SCRIPT: AtomicBool = AtomicBool::new(false);
/// True while a command received over OSC is being executed (non-interactive, like a script).
static IN_OSC: AtomicBool = AtomicBool::new(false);
static MIDI_TRANSPOSE: AtomicI8 = AtomicI8::new(0);
/// Set by `cmd_err!` when a command fails; checked after each script line.
static CMD_ERROR: AtomicBool = AtomicBool::new(false);
/// Directory of the config file; relative `load` paths are resolved from it.
pub(crate) static CONFIG_DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
/// Exact config file selected by `--config` or discovered at startup.
pub(crate) static CONFIG_FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
/// Anchor for all relative-path resolution. Set once at startup from `--working-dir`
/// / config `working_dir` / exe dir, and NEVER updated by plugins (some plugins,
/// e.g. Dexed/JUCE, mutate the process CWD during load). Always read this instead
/// of `std::env::current_dir()` for resolving user-typed paths.
pub(crate) static WORKING_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
pub(crate) static SCENE_MODE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub(crate) static SCENE_SESSIONS: std::sync::Mutex<Vec<PathBuf>> =
    std::sync::Mutex::new(Vec::new());
pub(crate) static SCENE_MANIFEST_DIR: std::sync::Mutex<Option<PathBuf>> =
    std::sync::Mutex::new(None);

pub(crate) fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The startup anchor for all relative-path resolution. Falls back to the live CWD
/// (and ultimately `.`) only before `WORKING_DIR` is set during `main()`.
pub(crate) fn working_dir() -> PathBuf {
    WORKING_DIR
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// Resolve a user-typed path against the startup working directory. Absolute paths
/// are returned unchanged; relative ones are joined to `working_dir()`. Never uses
/// the live CWD, which plugins (e.g. Dexed/JUCE) may have mutated.
pub(crate) fn resolve_against_working_dir(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        working_dir().join(path)
    }
}

pub(crate) fn default_config_dir() -> PathBuf {
    exe_dir().join(spaph_config::CONFIG_DIR_NAME)
}

pub(crate) fn config_dir() -> Option<PathBuf> {
    CONFIG_DIR.get().and_then(|d| d.clone())
}

/// Runtime state is a `state/` directory next to the `config/` directory.
pub(crate) fn state_dir() -> PathBuf {
    config_dir()
        .and_then(|d| d.parent().map(|p| p.join("state")))
        .unwrap_or_else(|| exe_dir().join("state"))
}

#[cfg(feature = "web")]
pub(crate) fn config_path() -> Option<PathBuf> {
    CONFIG_FILE
        .get()
        .and_then(|p| p.clone())
        .or_else(|| config_dir().map(|d| d.join(spaph_config::DEFAULT_CONFIG_NAME)))
}
pub(crate) static CONFIG: std::sync::OnceLock<std::sync::RwLock<Config>> =
    std::sync::OnceLock::new();

pub(crate) fn config() -> &'static std::sync::RwLock<Config> {
    CONFIG.get().expect("config initialized")
}
/// Current `load` nesting depth.
static LOAD_DEPTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Stack of directories of scripts currently being executed, used to resolve relative paths
/// (e.g. preset files) against the script's own location.
static SCRIPT_DIR_STACK: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn current_script_dir() -> Option<PathBuf> {
    SCRIPT_DIR_STACK.lock().unwrap().last().cloned()
}

/// Resolve a (possibly relative) path against the current script's directory when available,
/// so session files stay portable. Absolute paths are returned unchanged.
pub(crate) fn resolve_relative_to_script(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    if let Some(sd) = current_script_dir() {
        let cand = sd.join(path);
        if cand.exists() {
            return cand;
        }
        // Fall back to the script dir even if it doesn't exist yet, so save-time references resolve.
        return cand;
    }
    path.to_path_buf()
}

fn push_script_dir(dir: Option<PathBuf>) {
    if let Some(d) = dir {
        SCRIPT_DIR_STACK.lock().unwrap().push(d);
    }
}

fn pop_script_dir(pushed: bool) {
    if pushed {
        SCRIPT_DIR_STACK.lock().unwrap().pop();
    }
}
/// Maximum `load` nesting depth; deeper loads are refused with an error.
const MAX_LOAD_DEPTH: u32 = 8;

/// Print a command error and flag it, so a script can stop on it.
macro_rules! cmd_err {
    ($($arg:tt)*) => {{
        CMD_ERROR.store(true, Ordering::Relaxed);
        eprintln!($($arg)*);
    }};
}

pub(crate) fn split_args(line: &str) -> Vec<String> {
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

/// Resolve a plugin argument (numeric id or alias) to an id. Takes the manager lock, so it must
/// not be called while the lock is already held.
fn resolve_plugin_arg(token: &str) -> Option<u32> {
    manager().lock().unwrap().resolve(token)
}

/// Pick a device from `names`: a numeric token is an index from `audio list`; any other token
/// must be part of exactly one device name (case-insensitive).
fn match_device(token: &str, names: &[String]) -> std::result::Result<usize, String> {
    if let Ok(i) = token.parse::<usize>() {
        return Ok(i);
    }
    let needle = token.to_lowercase();
    let hits: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, n)| n.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    match hits.as_slice() {
        [i] => Ok(*i),
        [] => Err(format!("no audio device matches '{}'", token)),
        _ => {
            let list: Vec<String> = hits
                .iter()
                .map(|&i| format!("[{}] {}", i, names[i]))
                .collect();
            Err(format!(
                "audio device '{}' matches more than one device: {}",
                token,
                list.join(", ")
            ))
        }
    }
}

pub(crate) fn resolve_device_arg(token: &str) -> std::result::Result<usize, String> {
    if let Ok(i) = token.parse::<usize>() {
        return Ok(i);
    }
    let names = spaph_audio::list_devices().map_err(|e| e.to_string())?;
    match_device(token, &names)
}

pub(crate) fn load_plugin(
    path: &PathBuf,
    class_id: Option<&str>,
    alias: Option<&str>,
    auto: bool,
) -> Result<u32> {
    if SCENE_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        let path = path.clone();
        let identity = PluginIdentity {
            path: path.clone(),
            class_id: class_id.map(|s| s.to_string()),
        };
        let mut mgr = manager().lock().unwrap();
        let id = mgr
            .pop_pool(&identity)
            .ok_or_else(|| {
                SpaphError::Plugin(format!("no pooled plugin for {}", path.display()))
            })?;
        mgr.arm(id, alias)?;
        let instance = mgr.get_instance(id);
        drop(mgr);
        if let Some(inst) = instance {
            let _ = inst.lock().unwrap().activate();
        }
        println!("armed plugin #{}{}", id, alias.map(|a| format!(" as {}", a)).unwrap_or_default());
        return Ok(id);
    }

    // Allow loading by name from the scanned index.
    let (path, class_id) = if !path.exists() && path.components().count() == 1 {
        let text = std::fs::read_to_string(plugin_index_path()).unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        let mut found: Option<(PathBuf, Option<String>)> = None;
        if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
            for e in entries {
                let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("");
                if name.eq_ignore_ascii_case(&path.to_string_lossy()) {
                    let p = PathBuf::from(e.get("path").and_then(|x| x.as_str()).unwrap_or(""));
                    let cid = e
                        .get("class_id")
                        .and_then(|x| x.as_str())
                        .map(|s| s.to_string());
                    found = Some((p, cid));
                    break;
                }
            }
        }
        match found {
            Some((p, c)) => (p, c.or(class_id.map(|s| s.to_string()))),
            None => (path.clone(), class_id.map(|s| s.to_string())),
        }
    } else {
        (path.clone(), class_id.map(|s| s.to_string()))
    };
    tracing::info!("load: calling plugin loader for {}", path.display());
    let id = manager()
        .lock()
        .unwrap()
        .load_as_with_class(&path, alias, class_id.as_deref(), true)?;
    tracing::info!("load: plugin registered as #{}", id);
    let mgr = manager().lock().unwrap();
    let summary = mgr.list().into_iter().find(|s| s.id == id).unwrap();
    drop(mgr);
    println!("Loaded plugin #{}: {}", id, summary.name);
    println!("Vendor:  {}", summary.vendor);
    println!("Format:  {:?}", summary.format);
    println!("Inputs:  {}", summary.num_inputs);
    println!("Outputs: {}", summary.num_outputs);
    println!("Params:  {}", summary.num_params);
    // Activate the plugin before opening its editor: some plugins (e.g. sforzando) only paint
    // their UI correctly once processing has been started.
    if let Some(inst) = manager().lock().unwrap().get_instance(id) {
        let _ = inst.lock().unwrap().activate();
    }
    // Show the plugin editor by default, like `plugin show`. Failure (no GUI, or no display)
    // must not fail the load itself.
    match open_editor_window(id) {
        Ok(()) => {
            // Service the new window once immediately so it is painted without waiting for the
            // next console-loop tick.
            pump_editors();
            println!(
                "editor opened for plugin {} (plugin hide {} closes it)",
                id, id
            );
        }
        Err(e) => eprintln!("warning: could not open editor for plugin {}: {}", id, e),
    }
    // Auto-connect defaults only when explicitly requested (`auto`), so scripts and
    // interactive loads are consistent: connections are opt-in.
    if auto {
        if let Ok(cfg) = config().read() {
            if let Some(port) = &cfg.defaults.midi_input {
                midi_connect(port.clone(), id, None, None, MidiEventFilter::All, None);
                println!("  midi: connected to {}", port);
            }
            if let Some(dev) = &cfg.defaults.audio_output {
                let devs = spaph_audio::list_devices().unwrap_or_default();
                let idx = devs.iter().position(|d| d == dev);
                let mgr = manager().lock().unwrap();
                let inst = mgr.get_instance(id);
                let q = mgr.get_midi_queue(id);
                let gain = mgr.get_gain_handle(id);
                drop(mgr);
                if let (Some(inst), Some(q), Some(gain)) = (inst, q, gain) {
                    let _ = spaph_audio::set_output_device(idx);
                    if let Ok(_) = spaph_audio::arm(id, inst, gain, q) {
                        let name = spaph_audio::device_name(idx).unwrap_or_else(|| dev.clone());
                        // Armed state is tracked by spaph_audio (active_ids); no manager update needed.
                        println!("  audio: connected to {}", name);
                    } else {
                        eprintln!("warning: failed to arm audio for default device {}", dev);
                    }
                }
            }
        }
    }
    Ok(id)
}

/// Validate a session name (final path component) for portability/safety.
fn validate_session_name(name: &Path) -> Result<()> {
    let final_name = name.file_name().and_then(|s| s.to_str()).unwrap_or("");
    if final_name.is_empty() {
        return Err(SpaphError::Plugin("session name must not be empty".into()));
    }
    if final_name == "." || final_name == ".." {
        return Err(SpaphError::Plugin("invalid session name".into()));
    }
    for c in final_name.chars() {
        if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            return Err(SpaphError::Plugin(format!(
                "invalid character in session name: {:?}",
                c
            )));
        }
    }
    Ok(())
}

/// Resolve a session name to a runnable script path, extracting zips to a temp dir.
fn load_session(name: &Path) -> Result<PathBuf> {
    validate_session_name(name)?;
    let resolved = if name.is_absolute() {
        name.to_path_buf()
    } else {
        WORKING_DIR.get().cloned().unwrap_or_else(|| std::env::current_dir().unwrap_or_default()).join(name)
    };
    if resolved.is_dir() {
        let sp = resolved.join("session.spaph");
        if !sp.exists() {
            return Err(SpaphError::Plugin(format!(
                "no session.spaph in {}",
                resolved.display()
            )));
        }
        return Ok(sp);
    }
    let is_zip = resolved
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);
    if is_zip {
        let file = std::fs::File::open(&resolved).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        let tmp = std::env::temp_dir().join(format!("spaph_session_{}", std::process::id()));
        if tmp.exists() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        std::fs::create_dir_all(&tmp).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        archive
            .extract(&tmp)
            .map_err(|e| SpaphError::Plugin(e.to_string()))?;
        // session.spaph may be at tmp/session.spaph or one level deeper.
        let sp = tmp.join("session.spaph");
        if sp.exists() {
            return Ok(sp);
        }
        if let Ok(entries) = std::fs::read_dir(&tmp) {
            for e in entries.flatten() {
                let p = e.path().join("session.spaph");
                if p.exists() {
                    return Ok(p);
                }
            }
        }
        return Err(SpaphError::Plugin("no session.spaph in zip".into()));
    }
    if resolved.is_file() {
        return Ok(resolved);
    }
    Err(SpaphError::Plugin(format!(
        "session not found: {}",
        resolved.display()
    )))
}

fn collect_plugins_from_session(path: &Path) -> Result<Vec<PluginIdentity>> {
    let text = std::fs::read_to_string(path).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let mut out = Vec::new();
    for line in text.lines() {
        let parts = split_args(line);
        if parts.len() >= 3 && parts[0] == "plugin" && parts[1] == "load" {
            let raw = parts[2].as_str();
            let (path_str, class_id) = match raw.split_once(',') {
                Some((p, c)) => (p.to_string(), Some(c.to_string())),
                None => (raw.to_string(), None),
            };
            let p = PathBuf::from(&path_str);
            let p = if p.is_absolute() {
                p
            } else {
                path.parent().unwrap_or(Path::new(".")).join(p)
            };
            out.push(PluginIdentity {
                path: p,
                class_id,
            });
        }
    }
    Ok(out)
}

fn scene_start(manifest: &Path) -> Result<()> {
    if SCENE_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(SpaphError::Plugin(
            "scene already active (use 'scene end' first)".into(),
        ));
    }
    let manifest = if manifest.is_absolute() {
        manifest.to_path_buf()
    } else {
        WORKING_DIR
            .get()
            .cloned()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
            .join(manifest)
    };
    let text = std::fs::read_to_string(&manifest).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let sessions_arr = v
        .get("sessions")
        .and_then(|x| x.as_array())
        .ok_or_else(|| SpaphError::Plugin("scene manifest missing sessions".into()))?;
    let manifest_dir = manifest.parent().unwrap_or(Path::new("."));
    let mut sessions = Vec::new();
    for s in sessions_arr {
        let s = s
            .as_str()
            .ok_or_else(|| SpaphError::Plugin("invalid session path".into()))?;
        let p = manifest_dir.join(s);
        let p = if p.is_dir() {
            p.join("session.spaph")
        } else {
            p
        };
        if !p.exists() {
            return Err(SpaphError::Plugin(format!(
                "session not found: {}",
                p.display()
            )));
        }
        // Canonicalize so later comparisons (scene load) are path-stable regardless of
        // how the user spells the relative path.
        sessions.push(std::fs::canonicalize(&p).unwrap_or(p));
    }

    // Count max instances needed per identity across all sessions.
    let mut counts: std::collections::HashMap<PluginIdentity, usize> =
        std::collections::HashMap::new();
    for sp in &sessions {
        let identities = collect_plugins_from_session(sp)?;
        let mut per: std::collections::HashMap<PluginIdentity, usize> =
            std::collections::HashMap::new();
        for id in identities {
            *per.entry(id).or_default() += 1;
        }
        for (id, n) in per {
            let e = counts.entry(id).or_default();
            *e = (*e).max(n);
        }
    }

    // A scene starts from a clean slate: drop plugins left over from earlier
    // `session load` commands (and any previous scene state), and reset the
    // global transpose so it cannot leak into the scene's sessions.
    unload_all_instances();
    MIDI_TRANSPOSE.store(0, Ordering::Relaxed);

    // Load pool instances.
    {
        let mut mgr = manager().lock().unwrap();
        for (identity, count) in &counts {
            for _ in 0..*count {
                let id = mgr.load_as_with_class(
                    &identity.path,
                    None,
                    identity.class_id.as_deref(),
                    false,
                )?;
                mgr.push_pool(id);
            }
        }
    }

    *SCENE_SESSIONS.lock().unwrap() = sessions;
    *SCENE_MANIFEST_DIR.lock().unwrap() = Some(std::fs::canonicalize(manifest_dir).unwrap_or_else(|_| manifest_dir.to_path_buf()));
    SCENE_MODE.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

/// Unload every plugin instance, sinks before sources. Used when ending a scene
/// and when starting one (to clear state left by earlier session loads).
fn unload_all_instances() {
    let mgr = manager().lock().unwrap();
    let links = mgr.links(); // (target, source): source feeds target
    let ids: Vec<u32> = mgr.list().iter().map(|p| p.id).collect();
    drop(mgr);

    // Unload sinks (targets) before sources so that a plugin's dependencies
    // are still alive when it is dropped. This prevents dangling references
    // in plugins like amsynth that access freed memory during effClose.
    let mut ordered = Vec::with_capacity(ids.len());
    let mut remaining = ids;
    while !remaining.is_empty() {
        let batch: Vec<u32> = remaining
            .iter()
            .copied()
            .filter(|&id| {
                !links.iter().any(|&(target, source)| source == id && remaining.contains(&target))
            })
            .collect();
        if batch.is_empty() {
            ordered.extend(remaining.drain(..));
            break;
        }
        for id in &batch {
            remaining.retain(|&x| x != *id);
        }
        ordered.extend(batch);
    }

    // Per-plugin unload (same path as `plugin unload all`), in reverse dependency
    // order so that sinks are dropped before their sources.
    for id in &ordered {
        let _ = unload_plugin(*id);
    }
    manager().lock().unwrap().reset_next_id();
}

fn scene_end() {
    if !SCENE_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    unload_all_instances();
    MIDI_TRANSPOSE.store(0, Ordering::Relaxed);
    SCENE_MODE.store(false, std::sync::atomic::Ordering::Relaxed);
    SCENE_SESSIONS.lock().unwrap().clear();
    *SCENE_MANIFEST_DIR.lock().unwrap() = None;
}

/// Save the current session (plugins + connections + state).
///
/// Creates `<dir>/session.spaph` plus one preset file per plugin (`plugin_<n>.fxp` /
/// `plugin_<n>.vstpreset` depending on format). The script starts with `plugin unload all`
/// so loading it reproduces the session from a clean slate.
pub(crate) fn save_session(name: &Path, force: bool) -> Result<()> {
    let is_zip = name
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false);

    if is_zip {
        // Zip-only: build in a temp dir, then archive.
        let tmp = std::env::temp_dir().join(format!("spaph_session_{}", std::process::id()));
        if tmp.exists() {
            let _ = std::fs::remove_dir_all(&tmp);
        }
        std::fs::create_dir_all(&tmp).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        // Reuse the directory logic by saving into tmp, then zipping tmp contents to `name`.
        save_session_dir(&tmp, false)?;
        // zip tmp -> name
        zip_directory(&tmp, name)?;
        let _ = std::fs::remove_dir_all(&tmp);
        println!("session saved: {} (zip)", name.display());
        return Ok(());
    }

    // Directory mode.
    if name.exists() {
        if !force {
            return Err(SpaphError::Plugin(format!(
                "directory already exists: {} (use 'session overwrite' to replace)",
                name.display()
            )));
        }
        std::fs::remove_dir_all(name).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    }
    std::fs::create_dir_all(name).map_err(|e| SpaphError::Plugin(e.to_string()))?;

    save_session_dir(name, true)?;
    println!("session saved: {}", name.display());
    Ok(())
}

/// Inner implementation that writes session.spaph + preset files into `dir`.
fn save_session_dir(dir: &Path, _keep: bool) -> Result<()> {
    let mgr = manager().lock().unwrap();
    let plugins = mgr.list();

    // Map old (session) ids to aliases used after `plugin unload all`.
    let mut id_map: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    for (i, p) in plugins.iter().enumerate() {
        id_map.insert(p.id, format!("p{}", i + 1));
    }

    // Save each plugin's state to a sidecar file.
    let mut preset_lines: Vec<String> = Vec::new();
    for (i, p) in plugins.iter().enumerate() {
        let inst = mgr.get_instance(p.id);
        if let Some(inst) = inst {
            let ext = match p.format {
                spaph_types::PluginFormat::Vst2 => "fxp",
                spaph_types::PluginFormat::Vst3 => "vstpreset",
            };
            let fname = format!("plugin_{}.{}", i + 1, ext);
            let fpath = dir.join(&fname);
            let inst = inst.lock().unwrap();
            match inst.save_preset_file(&fpath) {
                Ok(_) => {
                    preset_lines.push(format!("plugin preset load \"p{}\" \"{}\"", i + 1, fname))
                }
                Err(e) => eprintln!("warning: could not save state for plugin {}: {}", p.id, e),
            }
        }
    }

    let mut lines: Vec<String> = Vec::new();
    lines.push("# spaph session".to_string());
    lines.push("plugin unload all".to_string());
    lines.push(String::new());

    for (i, p) in plugins.iter().enumerate() {
        let path_str = p.path.display().to_string();
        let load_arg = match &p.class_id {
            Some(c) => format!("{},{}", path_str, c),
            None => path_str,
        };
        let session_alias = p.alias.clone().unwrap_or_else(|| format!("p{}", i + 1));
        lines.push(format!("plugin load \"{}\" as \"{}\"", load_arg, session_alias));
    }

    if !preset_lines.is_empty() {
        lines.push(String::new());
        lines.extend(preset_lines);
    }

    let links = mgr.links();
    let mut link_lines: Vec<String> = Vec::new();
    for (dst, src) in &links {
        if let (Some(ns), Some(nd)) = (id_map.get(src), id_map.get(dst)) {
            link_lines.push(format!("plugin connect \"{}\" \"{}\"", ns, nd));
        }
    }
    if !link_lines.is_empty() {
        lines.push(String::new());
        lines.extend(link_lines);
    }

    let transpose = MIDI_TRANSPOSE.load(std::sync::atomic::Ordering::Relaxed);
    if transpose != 0 {
        lines.push(String::new());
        lines.push(format!("midi transpose {}", transpose));
    }

    let mut midi_lines: Vec<String> = Vec::new();
    for p in &plugins {
        for c in mgr.midi_connections(p.id) {
            let nid = &id_map[&p.id];
            let mut line = format!("midi connect \"{}\" \"{}\"", c.port, nid);
            if let Some((lo, hi)) = c.note_range {
                line.push_str(&format!(" only {}-{}", note_name(lo), note_name(hi)));
            }
            if let Some(ch) = c.channel {
                line.push_str(&format!(" {}", ch));
            }
            match c.event_filter {
                MidiEventFilter::NotesOnly => line.push_str(" NOCC"),
                MidiEventFilter::CcOnly => line.push_str(" CC"),
                MidiEventFilter::All => {}
            }
            if let Some(t) = c.transpose {
                line.push_str(&format!(" transpose {}", t));
            }
            midi_lines.push(line);
        }
    }
    if !midi_lines.is_empty() {
        lines.push(String::new());
        lines.extend(midi_lines);
    }

    // Audio devices are identified by startup default (--audio-device / config), not by a
    // (possibly unstable) index or name, so the session stays portable across machines.
    let mut audio_lines: Vec<String> = Vec::new();
    for p in &plugins {
        if spaph_audio::active_ids().contains(&p.id) {
            let nid = &id_map[&p.id];
            audio_lines.push(format!("audio connect \"{}\"", nid));
        }
    }
    if !audio_lines.is_empty() {
        lines.push(String::new());
        lines.extend(audio_lines);
    }

    let mut vol_lines: Vec<String> = Vec::new();
    for p in &plugins {
        let g = mgr.get_gain(p.id).unwrap_or(1.0);
        if (g - 1.0).abs() > 1e-6 {
            let nid = &id_map[&p.id];
            vol_lines.push(format!("plugin gain \"{}\" {}", nid, g));
        }
    }
    if !vol_lines.is_empty() {
        lines.push(String::new());
        lines.extend(vol_lines);
    }

    drop(mgr);

    let script_path = dir.join("session.spaph");
    std::fs::write(&script_path, lines.join("\n") + "\n")
        .map_err(|e| SpaphError::Plugin(e.to_string()))?;

    Ok(())
}

fn zip_directory(dir: &Path, out: &Path) -> Result<()> {
    use std::fs::{self, File};
    use std::io::{Read, Write};

    use zip::CompressionMethod;
    use zip::ZipWriter;
    use zip::write::FileOptions;

    let file = File::create(out).map_err(|e| SpaphError::Plugin(e.to_string()))?;
    let mut zw = ZipWriter::new(file);
    let options = FileOptions::default().compression_method(CompressionMethod::Deflated);

    let root_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();

    zw.add_directory(format!("{}/", root_name), options)
        .map_err(|e| SpaphError::Plugin(e.to_string()))?;

    fn add_dir(
        zw: &mut ZipWriter<File>,
        base: &Path,
        prefix: &str,
        options: zip::write::FileOptions<()>,
    ) -> Result<()> {
        for entry in fs::read_dir(base).map_err(|e| SpaphError::Plugin(e.to_string()))? {
            let entry = entry.map_err(|e| SpaphError::Plugin(e.to_string()))?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let zip_path = format!("{}{}", prefix, name);
            if path.is_dir() {
                zw.add_directory(format!("{}/", zip_path), options)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
                add_dir(zw, &path, &format!("{}/", zip_path), options)?;
            } else {
                let mut f = File::open(&path).map_err(|e| SpaphError::Plugin(e.to_string()))?;
                let mut buf = Vec::new();
                f.read_to_end(&mut buf)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
                zw.start_file(zip_path, options)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
                zw.write_all(&buf)
                    .map_err(|e| SpaphError::Plugin(e.to_string()))?;
            }
        }
        Ok(())
    }

    add_dir(&mut zw, dir, &format!("{}/", root_name), options)?;

    zw.finish().map_err(|e| SpaphError::Plugin(e.to_string()))?;
    Ok(())
}

pub(crate) fn plugin_index_path() -> PathBuf {
    state_dir().join("plugin-index.json")
}

pub(crate) fn web_plugin_id(path: &str, class_id: Option<&str>) -> String {
    // Stable, deterministic, web-only opaque id. Not security.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in path
        .as_bytes()
        .iter()
        .chain(std::iter::once(&0u8))
        .chain(class_id.unwrap_or("").as_bytes())
    {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

#[cfg(feature = "web")]
pub(crate) fn ensure_web_ids(entries: &mut [serde_json::Value]) {
    for e in entries {
        let Some(obj) = e.as_object_mut() else {
            continue;
        };
        let has = obj.get("web_id").and_then(|v| v.as_str()).is_some();
        if has {
            continue;
        }
        let path = obj.get("path").and_then(|v| v.as_str()).unwrap_or("");
        let class_id = obj.get("class_id").and_then(|v| v.as_str());
        obj.insert(
            "web_id".into(),
            serde_json::Value::String(web_plugin_id(path, class_id)),
        );
    }
}

#[cfg(feature = "web")]
pub(crate) fn read_plugin_index() -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(plugin_index_path()).unwrap_or_default();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let mut entries = v
        .get_mut("entries")
        .and_then(|e| e.as_array_mut())
        .map(|a| std::mem::take(a))
        .unwrap_or_default();
    ensure_web_ids(&mut entries);
    entries
}

#[cfg(feature = "web")]
pub(crate) fn find_index_entry_by_web_id(web_id: &str) -> Option<serde_json::Value> {
    read_plugin_index()
        .into_iter()
        .find(|e| e.get("web_id").and_then(|v| v.as_str()) == Some(web_id))
}

pub(crate) fn scan_plugins() -> Result<()> {
    let cfg = config().read().map(|c| c.clone()).unwrap_or_default();
    if cfg.plugin_dirs.is_empty() {
        eprintln!("warning: no plugin_dirs configured in spaph.json; nothing to scan");
        return Ok(());
    }
    let mut entries = Vec::new();
    for root in &cfg.plugin_dirs {
        let root = spaph_config::expand_home(root);
        if !root.exists() {
            continue;
        }
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            let rd = match std::fs::read_dir(&dir) {
                Ok(r) => r,
                Err(_) => continue,
            };
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    if p.extension().map(|e| e == "vst3").unwrap_or(false) {
                        let bundle = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let classes = spaph_vst3::list_classes(&p).unwrap_or_default();
                        if classes.is_empty() {
                            let path = p.display().to_string();
                            entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": bundle, "format": "VST3", "path": path, "bundle_name": bundle}));
                        } else {
                            for (name, cid) in classes {
                                let path = p.display().to_string();
                                entries.push(serde_json::json!({"web_id": web_plugin_id(&path, Some(&cid)), "name": name, "format": "VST3", "path": path, "class_id": cid, "bundle_name": bundle}));
                            }
                        }
                        continue;
                    }
                    if p.extension().map(|e| e == "lv2").unwrap_or(false) {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let path = p.display().to_string();
                        entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": name, "format": "LV2", "path": path}));
                        continue;
                    }
                    stack.push(p);
                } else {
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_lowercase();
                    if ext == "so" || ext == "dll" || ext == "vst" {
                        let name = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_string();
                        let path = p.display().to_string();
                        entries.push(serde_json::json!({"web_id": web_plugin_id(&path, None), "name": name, "format": "VST2", "path": path}));
                    }
                }
            }
        }
    }
    let index = serde_json::json!({"version": 1, "entries": entries});
    std::fs::create_dir_all(state_dir()).map_err(|e| {
        spaph_types::SpaphError::Plugin(format!(
            "cannot create state directory {}: {}",
            state_dir().display(),
            e
        ))
    })?;
    std::fs::write(
        plugin_index_path(),
        serde_json::to_string_pretty(&index).unwrap(),
    )
    .map_err(|e| spaph_types::SpaphError::Plugin(e.to_string()))?;
    println!(
        "Scanned {} plugins -> {}",
        entries.len(),
        plugin_index_path().display()
    );
    Ok(())
}

fn list_available(pattern: Option<&str>) -> Result<()> {
    let path = plugin_index_path();
    let text = std::fs::read_to_string(&path).map_err(|e| {
        spaph_types::SpaphError::Plugin(format!("no index (run 'plugin scan'): {}", e))
    })?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| spaph_types::SpaphError::Plugin(e.to_string()))?;
    if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
        let filtered: Vec<&serde_json::Value> = entries
            .iter()
            .filter(|e| match pattern {
                None => true,
                Some(p) => {
                    let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    let bundle = e.get("bundle_name").and_then(|x| x.as_str()).unwrap_or("");
                    let lower = p.to_lowercase();
                    name.to_lowercase().contains(&lower) || bundle.to_lowercase().contains(&lower)
                }
            })
            .collect();
        println!("{} matching plugins:", filtered.len());
        for e in filtered {
            let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("?");
            let fmt = e.get("format").and_then(|x| x.as_str()).unwrap_or("?");
            let path = e.get("path").and_then(|x| x.as_str()).unwrap_or("?");
            println!("  [{}] {}  {}", fmt, name, path);
        }
    }
    Ok(())
}

pub(crate) fn fav_file_path() -> PathBuf {
    state_dir().join("plugin-favorites.json")
}

pub(crate) fn load_favorites() -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(fav_file_path()).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    v.get("favorites")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn save_favorites(favs: &[serde_json::Value]) -> Result<()> {
    let index = serde_json::json!({"version": 1, "favorites": favs});
    std::fs::create_dir_all(state_dir()).map_err(|e| {
        spaph_types::SpaphError::Plugin(format!(
            "cannot create state directory {}: {}",
            state_dir().display(),
            e
        ))
    })?;
    std::fs::write(
        fav_file_path(),
        serde_json::to_string_pretty(&index).unwrap(),
    )
    .map_err(|e| spaph_types::SpaphError::Plugin(e.to_string()))?;
    Ok(())
}

#[cfg(feature = "web")]
pub(crate) fn save_config_defaults() -> std::result::Result<(), String> {
    let Some(path) = config_path() else {
        return Err("no config file path".into());
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    let cfg = config().read().map_err(|e| e.to_string())?.clone();
    let text = serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

fn resolve_plugin_ref(token: &str) -> Result<(String, Option<String>, String)> {
    // returns (path, class_id, name)
    let (path_str, class_id) = match token.split_once(',') {
        Some((p, c)) => (p.to_string(), Some(c.to_string())),
        None => (token.to_string(), None),
    };
    if std::path::Path::new(&path_str).exists() || path_str.contains('/') {
        let name = std::path::Path::new(&path_str)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&path_str)
            .to_string();
        return Ok((path_str, class_id, name));
    }
    // search index by name
    let text = std::fs::read_to_string(plugin_index_path()).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    if let Some(entries) = v.get("entries").and_then(|e| e.as_array()) {
        for e in entries {
            let name = e.get("name").and_then(|x| x.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case(&path_str) {
                let path = e
                    .get("path")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let cid = e
                    .get("class_id")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
                    .or(class_id);
                return Ok((path, cid, name.to_string()));
            }
        }
    }
    Err(spaph_types::SpaphError::Plugin(format!(
        "plugin not found: {}",
        token
    )))
}

fn fav_add(token: &str) -> Result<()> {
    let (path, class_id, name) = resolve_plugin_ref(token)?;
    let mut favs = load_favorites();
    // dedup
    let exists = favs.iter().any(|f| {
        f.get("path").and_then(|x| x.as_str()) == Some(&path)
            && f.get("class_id").and_then(|x| x.as_str()) == class_id.as_deref()
    });
    if !exists {
        favs.push(serde_json::json!({"path": path, "class_id": class_id, "name": name}));
        save_favorites(&favs)?;
        println!("Added favorite: {}", name);
    } else {
        println!("Already a favorite: {}", name);
    }
    Ok(())
}

fn fav_remove(token: &str) -> Result<()> {
    let (path, class_id, _) =
        resolve_plugin_ref(token).unwrap_or((token.to_string(), None, token.to_string()));
    let mut favs = load_favorites();
    let before = favs.len();
    favs.retain(|f| {
        !(f.get("path").and_then(|x| x.as_str()) == Some(&path)
            && f.get("class_id").and_then(|x| x.as_str()) == class_id.as_deref())
    });
    save_favorites(&favs)?;
    println!("Removed {} favorite(s)", before - favs.len());
    Ok(())
}

fn fav_list() -> Result<()> {
    let favs = load_favorites();
    if favs.is_empty() {
        println!("(no favorites)");
    } else {
        println!("{} favorites:", favs.len());
        for f in favs {
            let name = f.get("name").and_then(|x| x.as_str()).unwrap_or("?");
            let path = f.get("path").and_then(|x| x.as_str()).unwrap_or("?");
            let cid = f.get("class_id").and_then(|x| x.as_str()).unwrap_or("");
            if cid.is_empty() {
                println!("  {}  {}", name, path);
            } else {
                println!("  {}  {}  ({})", name, path, cid);
            }
        }
    }
    Ok(())
}

fn print_help_all() {
    println!("spaph - Simple Portable Audio Plugins Host");
    println!("Commands:");
    println!("  help                          Show this help");
    println!(
        "  plugin load <path>[,<class>] [as <name>] [auto]  Load a plugin; optional class, alias, auto-connect"
    );
    println!("  plugin fav add <name-or-path>   Add a plugin to favorites");
    println!("  plugin fav remove <name-or-path> Remove a plugin from favorites");
    println!("  plugin scan                    Scan plugin_dirs and build plugin-index.json");
    println!("  plugin classes <path>          List the plugin classes contained in a VST3 bundle");
    println!("  plugin list                   List loaded plugins");
    println!("  plugin list avail [pattern]    List available plugins from the index");
    println!("  plugin list fav [pattern]      List favorite plugins");
    println!(
        "  plugin unload <id|all>        Unload a plugin by id or alias, or all plugins (also disconnects MIDI and audio)"
    );
    println!(
        "  plugin show <id>              Open plugin editor window (VST2 and VST3); prompt stays usable"
    );
    println!("  plugin hide <id>              Close plugin editor window");
    println!(
        "  plugin connect <src> <dst>    Feed plugin <src>'s output into plugin <dst>'s audio input"
    );
    println!("  plugin disconnect <dst>       Remove the audio input link of plugin <dst>");
    println!("  plugin preset list <id>       List presets of a plugin");
    println!("  plugin preset select <id> <n> Select a preset (1-based)");
    println!("  plugin preset scan <dir>      Scan a directory for preset files");
    println!("  plugin preset load <id> <file> Load a preset file into a plugin");
    println!("  plugin preset save <id> <file> Save current state as preset file");
    println!("  plugin param list <id>         List plugin parameters");
    println!("  plugin param get <id> <idx>   Get a parameter value");
    println!("  plugin param set <id> <idx> <value>  Set a parameter value");
    println!("  plugin gain <id> <level>      Set host-side output gain for a plugin");
    println!("  midi list                     List virtual devices and MIDI input ports");
    println!("  midi listen <virtual> [ch]    Capture MIDI input, optional channel filter 1..=16");
    println!(
        "  midi connect <virtual> <id> [only <range>] [ch] [NOCC|CC|ALL] [transpose <offset>]  Connect MIDI"
    );
    println!("  midi device                   Show virtual MIDI devices (midi1..midiN) and bindings");
    println!("  midi device <virtual> <name|index>  Bind virtual device to a real MIDI input (rest of line)");
    println!("  midi device <virtual>         Disconnect virtual device from its real input");
    println!("  midi disconnect               Stop all MIDI connections");
    println!("  midi stats [reset]            Show or reset MIDI event counters");
    println!("  midi transpose [<offset>]     Set or show global MIDI transpose in semitones");
    println!("  midi disconnect <virtual> <id> [ch]  Disconnect one MIDI connection");
    println!("  audio list                    List audio output devices");
    println!("  backend list                  List available audio backends");
    println!("  audio connect <id>            Connect plugin output to the current audio device");
    println!(
        "  audio device <name|index>     Set the current audio output device (restarts stream)"
    );
    println!("  audio disconnect [id]         Disconnect audio (one or all)");
    println!("  audio master <level>          Set master output gain");
    println!("  backing                      Show backing track status");
    println!("  backing load <name>           Load a backing track (name may contain spaces)");
    println!("  backing unload                Unload the backing track");
    println!("  backing play                  Start playback");
    println!("  backing pause                 Pause playback");
    println!("  backing stop                  Stop playback");
    println!("  backing begin                 Seek to the beginning");
    println!("  backing seek <seconds>        Seek by a relative number of seconds");
    println!("  backing gain <level>          Set backing track volume (absolute dB)");
    println!("  disconnect all                Stop all audio and MIDI connections");
    println!("  disconnect audio              Stop all audio connections");
    println!("  disconnect midi               Stop all MIDI connections");
    println!(
        "  exec <script> [name=value...] Run a script file (relative to the config file folder), passing its parameters"
    );
    println!(
        "  session save <name>           Save current session (directory, or .zip if name ends in .zip)"
    );
    println!("  session overwrite <name>      Replace an existing saved session (force)");
    println!("  session load <name>           Load a saved session (directory or .zip)");
    println!("  quit | exit                   Exit the shell");
}


fn print_help() {
    println!("spaph - Simple Portable Audio Plugins Host");
    println!("Commands:");
    println!("  help [topic|all]              Show this help, a topic, or all commands");
    println!("  quit | exit                   Exit the shell");
    println!("  disconnect all|audio|midi     Tear down connections");
    println!("  backend list                  List audio backends");
    println!("  exec <script> [name=value...]  Run a script");
    println!("  session save|overwrite|load   Save, replace, or load a session");
    println!();
    println!("Topics: plugin, midi, audio, backing, session, disconnect, exec, all");
    println!("Use 'help <topic>' for details, or 'help all' for the full list.");
}

fn print_help_plugin() {
    println!("spaph - plugin commands:");
    println!(
        "  plugin load <path>[,<class>] [as <name>] [auto]  Load a plugin; optional class, alias, auto-connect"
    );
    println!("  plugin fav add <name-or-path>   Add a plugin to favorites");
    println!("  plugin fav remove <name-or-path> Remove a plugin from favorites");
    println!("  plugin scan                    Scan plugin_dirs and build plugin-index.json");
    println!("  plugin classes <path>          List the plugin classes contained in a VST3 bundle");
    println!("  plugin list                   List loaded plugins");
    println!("  plugin list avail [pattern]    List available plugins from the index");
    println!("  plugin list fav [pattern]      List favorite plugins");
    println!(
        "  plugin unload <id|all>        Unload a plugin by id or alias, or all plugins (also disconnects MIDI and audio)"
    );
    println!(
        "  plugin show <id>              Open plugin editor window (VST2 and VST3); prompt stays usable"
    );
    println!("  plugin hide <id>              Close plugin editor window");
    println!(
        "  plugin connect <src> <dst>    Feed plugin <src>'s output into plugin <dst>'s audio input"
    );
    println!("  plugin disconnect <dst>       Remove the audio input link of plugin <dst>");
    println!("  plugin preset list <id>       List presets of a plugin");
    println!("  plugin preset select <id> <n> Select a preset (1-based)");
    println!("  plugin preset scan <dir>      Scan a directory for preset files");
    println!("  plugin preset load <id> <file> Load a preset file into a plugin");
    println!("  plugin preset save <id> <file> Save current state as a preset file");
    println!("  plugin param list <id>         List plugin parameters");
    println!("  plugin param get <id> <idx>   Get a parameter value");
    println!("  plugin param set <id> <idx> <value>  Set a parameter value");
    println!("  plugin gain <id> <level>      Set host-side output gain for a plugin");
}

fn print_help_midi() {
    println!("spaph - midi commands:");
    println!("  midi list                     List virtual devices and MIDI input ports");
    println!("  midi listen <virtual> [ch]    Capture MIDI input, optional channel filter 1..=16");
    println!(
        "  midi connect <virtual> <id> [only <range>] [ch] [NOCC|CC|ALL] [transpose <offset>]  Connect MIDI"
    );
    println!("  midi device                   Show virtual MIDI devices (midi1..midiN) and bindings");
    println!("  midi device <virtual> <name|index>  Bind virtual device to a real MIDI input (rest of line)");
    println!("  midi device <virtual>         Disconnect virtual device from its real input");
    println!("  midi disconnect               Stop all MIDI connections");
    println!("  midi stats [reset]            Show or reset MIDI event counters");
    println!("  midi transpose [<offset>]     Set or show global MIDI transpose in semitones");
    println!("  midi disconnect <virtual> <id> [ch]  Disconnect one MIDI connection");
}

fn print_help_audio() {
    println!("spaph - audio commands:");
    println!("  audio list                    List audio output devices");
    println!("  backend list                  List available audio backends");
    println!("  audio connect <id>            Connect plugin output to the current audio device");
    println!(
        "  audio device <name|index>     Set the current audio output device (restarts stream)"
    );
    println!("  audio disconnect [id]         Disconnect audio (one or all)");
    println!("  audio master <level>          Set master output gain");
}

fn print_help_backing() {
    println!("spaph - backing commands:");
    println!("  backing                      Show backing track status");
    println!("  backing load <name>           Load a backing track (name may contain spaces)");
    println!("  backing unload                Unload the backing track");
    println!("  backing play                  Start playback");
    println!("  backing pause                 Pause playback");
    println!("  backing stop                  Stop playback");
    println!("  backing begin                 Seek to the beginning");
    println!("  backing seek <seconds>        Seek by a relative number of seconds");
    println!("  backing gain <level>          Set backing track volume (absolute dB)");
}

fn print_help_session() {
    println!("spaph - session commands:");
    println!(
        "  session save <name>           Save current session (directory, or .zip if name ends in .zip)"
    );
    println!("  session overwrite <name>      Replace an existing saved session (force)");
    println!("  session load <name>           Load a saved session (directory or .zip)");
}

fn print_help_disconnect() {
    println!("spaph - disconnect commands:");
    println!("  disconnect all                Stop all audio and MIDI connections");
    println!("  disconnect audio              Stop all audio connections");
    println!("  disconnect midi               Stop all MIDI connections");
}

fn print_help_exec() {
    println!("spaph - exec:");
    println!(
        "  exec <script> [name=value...] Run a script file (relative to the config file folder), passing its parameters"
    );
}

fn midi_name(ev: &MidiEvent) -> String {
    // basic pretty print
    if ev.data.is_empty() {
        return format!("ts={} <empty>", ev.timestamp);
    }
    let status = ev.data[0];
    match status & 0xF0 {
        0x90 => format!(
            "ts={} NoteOn ch{} note{} vel{}",
            ev.timestamp,
            status & 0x0F,
            ev.data.get(1).copied().unwrap_or(0),
            ev.data.get(2).copied().unwrap_or(0)
        ),
        0x80 => format!(
            "ts={} NoteOff ch{} note{} vel{}",
            ev.timestamp,
            status & 0x0F,
            ev.data.get(1).copied().unwrap_or(0),
            ev.data.get(2).copied().unwrap_or(0)
        ),
        0xB0 => format!(
            "ts={} CC ch{} ctrl{} val{}",
            ev.timestamp,
            status & 0x0F,
            ev.data.get(1).copied().unwrap_or(0),
            ev.data.get(2).copied().unwrap_or(0)
        ),
        0xC0 => format!(
            "ts={} ProgramChange ch{} prog{}",
            ev.timestamp,
            status & 0x0F,
            ev.data.get(1).copied().unwrap_or(0)
        ),
        _ => format!("ts={} bytes {:?}", ev.timestamp, ev.data),
    }
}

fn midi_listen(port: &str, channel: Option<u8>) {
    let listener = if let Ok(idx) = port.parse::<usize>() {
        spaph_midi::open_input(idx)
    } else {
        spaph_midi::open_input_by_name(port)
    };
    let listener = match listener {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: {}", e);
            return;
        }
    };
    println!("Listening on '{}'. Press Enter to stop.", port);
    use std::sync::atomic::{AtomicBool, Ordering};
    let stop = Arc::new(AtomicBool::new(false));
    let listener = Arc::new(Mutex::new(listener));
    let l2 = listener.clone();
    let stop2 = stop.clone();
    let handle = std::thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            let res = {
                let l = l2.lock().unwrap();
                l.rx.recv_timeout(Duration::from_millis(100))
            };
            match res {
                Ok(ev) => {
                    if midi_matches(&ev.data, channel) {
                        println!("{}", midi_name(&ev));
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {}
            }
        }
    });
    // wait for enter
    let mut buf = String::new();
    let _ = std::io::stdin().read_line(&mut buf);
    stop.store(true, Ordering::Relaxed);
    drop(listener);
    let _ = handle.join();
    println!("stopped.");
}

fn midi_channel_of(msg: &[u8]) -> Option<u8> {
    if msg.is_empty() {
        return None;
    }
    let status = msg[0];
    if (0x80..=0xEF).contains(&status) {
        Some((status & 0x0F) + 1)
    } else {
        None
    }
}

fn midi_matches(msg: &[u8], filter: Option<u8>) -> bool {
    match (filter, midi_channel_of(msg)) {
        (Some(f), Some(ch)) => f == ch,
        _ => true,
    }
}

fn parse_midi_channel(s: &str) -> std::result::Result<u8, String> {
    match s.parse::<u8>() {
        Ok(c) if (1..=16).contains(&c) => Ok(c),
        _ => Err(format!("midi channel must be 1..=16, got '{}'", s)),
    }
}

/// Whether a MIDI event passes the connection's note-range and event-type filter.
fn midi_event_passes(data: &[u8], note_range: Option<(u8, u8)>, filter: MidiEventFilter) -> bool {
    if data.is_empty() {
        return true;
    }
    let status = data[0] & 0xF0;
    let is_note = status == 0x80 || status == 0x90;
    let is_cc = status == 0xB0;
    match filter {
        MidiEventFilter::NotesOnly => {
            if !is_note {
                return false;
            }
        }
        MidiEventFilter::CcOnly => {
            if !is_cc {
                return false;
            }
        }
        MidiEventFilter::All => {}
    }
    if is_note {
        if let Some((lo, hi)) = note_range {
            if data.len() >= 2 {
                let note = data[1];
                if note < lo || note > hi {
                    return false;
                }
            }
        }
    }
    true
}

/// Transpose the note number of note-related MIDI messages by `offset` semitones.
/// Status bytes 0x80/0x90/0xA0 carry a note number in data[1]; other messages
/// are returned unchanged. Out-of-range notes are clamped to 0..=127.
pub(crate) fn transpose_midi_event(data: &[u8], offset: i8) -> Vec<u8> {
    if data.is_empty() || offset == 0 {
        return data.to_vec();
    }
    let status = data[0] & 0xF0;
    if (status == 0x80 || status == 0x90 || status == 0xA0) && data.len() >= 2 {
        let mut out = data.to_vec();
        let note = out[1] as i16 + offset as i16;
        out[1] = note.clamp(0, 127) as u8;
        out
    } else {
        data.to_vec()
    }
}

/// Render a MIDI note number as a note name (C4 = 60).
pub(crate) fn note_name(n: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = (n as i32) / 12 - 1;
    let pc = (n % 12) as usize;
    format!("{}{}", NAMES[pc], octave)
}

/// Parse a note name (e.g. "C4", "G#3", "Bb2", "C-1") into a MIDI note number (C4 = 60).
fn parse_note(s: &str) -> Option<u8> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut chars = s.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let pitch_class = match letter {
        'C' => 0i32,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let (acc, oct_str) = if rest.starts_with('#') || rest.starts_with('b') {
        (&rest[..1], &rest[1..])
    } else {
        ("", rest.as_str())
    };
    let acc_offset: i32 = match acc {
        "#" => 1,
        "b" => -1,
        _ => 0,
    };
    let octave: i32 = oct_str.parse().ok()?;
    let note = (octave + 1) * 12 + pitch_class + acc_offset;
    if !(0..=127).contains(&note) {
        return None;
    }
    Some(note as u8)
}

/// Parse a note range "Lo-Hi" (inclusive) into (min, max). A single note "C4" becomes (n, n).
fn parse_note_range(s: &str) -> Option<(u8, u8)> {
    let s = s.trim();
    // find separator '-' followed by a letter (handles negative octaves like C-1)
    let bytes = s.as_bytes();
    let mut sep = None;
    for i in 0..bytes.len() {
        if bytes[i] == b'-' && i + 1 < bytes.len() && (bytes[i + 1] as char).is_ascii_alphabetic() {
            sep = Some(i);
            break;
        }
    }
    if let Some(i) = sep {
        let lo = parse_note(&s[..i])?;
        let hi = parse_note(&s[i + 1..])?;
        if lo > hi {
            return None;
        }
        Some((lo, hi))
    } else {
        let n = parse_note(s)?;
        Some((n, n))
    }
}

/// Connect a virtual MIDI device (`midi1`..) to a plugin.
///
/// The bus must be configured and bound to a real device (`midi device <bus> <device>`)
/// before this is called: an unknown or unbound bus is an error and nothing is
/// registered. The connection is stored under the *bus* name, so sessions only
/// ever contain the virtual name, never a real device name.
pub(crate) fn midi_connect(
    bus: String,
    plugin_id: u32,
    channel: Option<u8>,
    note_range: Option<(u8, u8)>,
    event_filter: MidiEventFilter,
    transpose: Option<i8>,
) {
    use std::sync::atomic::Ordering;
    let mgr = manager().lock().unwrap();
    let q = mgr.get_midi_queue(plugin_id);
    drop(mgr);
    let q = match q {
        Some(q) => q,
        None => {
            cmd_err!("plugin {} not found", plugin_id);
            return;
        }
    };
    // Fail fast: the bus must exist and be bound before anything is registered.
    let device = match virtual_midi_bound_device(&bus) {
        Ok(d) => d,
        Err(e) => {
            cmd_err!("{}", e);
            return;
        }
    };
    let port_name = bus.clone();
    // reject duplicate connection (same port + same channel filter) with a warning
    let existing = {
        let mgr = manager().lock().unwrap();
        mgr.midi_connections(plugin_id).iter().any(|c| {
            c.port == port_name
                && c.channel == channel
                && c.note_range == note_range
                && c.event_filter == event_filter
        })
    };
    {
        let mut mgr = manager().lock().unwrap();
        if let Err(e) = mgr.add_midi_connection(
            plugin_id,
            port_name.clone(),
            channel,
            note_range,
            event_filter,
            transpose,
        ) {
            eprintln!("warning: {}", e);
            return;
        }
    }
    if existing {
        let conns = midi_connections().lock().unwrap();
        if let Some(conn) = conns.iter().find(|c| {
            c.port == port_name && c.plugin_id == plugin_id && c.channel == channel
                && c.note_range == note_range && c.event_filter == event_filter
        }) {
            conn.has_transpose_override
                .store(transpose.is_some(), Ordering::Relaxed);
            conn.transpose_override
                .store(transpose.unwrap_or(0), Ordering::Relaxed);
        }
        drop(conns);
        println!(
            "midi connection updated (port {}) for plugin {}",
            bus, plugin_id
        );
        return;
    }
    let conn = spawn_midi_subscription(
        device,
        port_name,
        plugin_id,
        channel,
        note_range,
        event_filter,
        transpose,
        q,
    );
    midi_connections().lock().unwrap().push(conn);
}

/// Spawn the listener thread feeding one plugin from one real device on behalf of
/// virtual bus `bus` (stored as the connection's port). The thread opens the real
/// `device` by name; on failure it removes the stored (bus) connection from the core.
#[allow(clippy::too_many_arguments)]
fn spawn_midi_subscription(
    device: String,
    bus: String,
    plugin_id: u32,
    channel: Option<u8>,
    note_range: Option<(u8, u8)>,
    event_filter: MidiEventFilter,
    transpose: Option<i8>,
    q: Arc<Mutex<Vec<MidiEvent>>>,
) -> MidiConn {
    use std::sync::atomic::{AtomicBool, Ordering};
    let route_transpose = Arc::new(AtomicI8::new(transpose.unwrap_or(0)));
    let route_has_transpose = Arc::new(AtomicBool::new(transpose.is_some()));
    let route_transpose_for_conn = route_transpose.clone();
    let route_has_transpose_for_conn = route_has_transpose.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let device_for_thread = device.clone();
    let bus_for_thread = bus.clone();
    let stop_for_conn = stop.clone();
    let note_range_for_thread = note_range;
    let event_filter_for_thread = event_filter;
    let handle = std::thread::spawn(move || {
        let listener = spaph_midi::open_input_by_name(&device_for_thread);
        let listener = match listener {
            Ok(l) => l,
            Err(e) => {
                cmd_err!("error: {}", e);
                manager().lock().unwrap().remove_midi_connection(
                    plugin_id,
                    &bus_for_thread,
                    channel,
                );
                return;
            }
        };
        println!(
            "midi connected (virtual device {} via '{}') to plugin {}",
            bus_for_thread, device_for_thread, plugin_id
        );
        loop {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            match listener
                .rx
                .recv_timeout(std::time::Duration::from_millis(100))
            {
                Ok(ev) => {
                    spaph_audio::midi_stats::on_received();

                    if midi_matches(&ev.data, channel)
                        && midi_event_passes(
                            &ev.data,
                            note_range_for_thread,
                            event_filter_for_thread,
                        )
                    {
                        spaph_audio::midi_stats::on_queued();
                        let offset = if route_has_transpose.load(Ordering::Relaxed) {
                            route_transpose.load(Ordering::Relaxed)
                        } else {
                            MIDI_TRANSPOSE.load(Ordering::Relaxed)
                        };
                        let mut ev = ev;
                        if offset != 0 {
                            ev.data = transpose_midi_event(&ev.data, offset);
                        }
                        let mut q = q.lock().unwrap();
                        q.push(ev);
                    } else {
                        spaph_audio::midi_stats::on_filtered();
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {}
            }
        }
    });
    MidiConn {
        port: bus,
        plugin_id,
        channel,
        note_range,
        event_filter,
        transpose_override: route_transpose_for_conn,
        has_transpose_override: route_has_transpose_for_conn,
        stop: stop_for_conn,
        handle,
    }
}

/// Restart every subscription of `bus` on its (new) bound device, keeping each
/// subscription's plugin, filters and transpose. No-op when nothing is subscribed.
fn respawn_virtual_bus_subscriptions(bus: &str) {
    use std::sync::atomic::Ordering;
    type Spec = (
        u32,
        Option<u8>,
        Option<(u8, u8)>,
        MidiEventFilter,
        Option<i8>,
    );
    let specs: Vec<Spec> = {
        let conns = midi_connections().lock().unwrap();
        conns
            .iter()
            .filter(|c| c.port == bus)
            .map(|c| {
                let transpose = if c.has_transpose_override.load(Ordering::Relaxed) {
                    Some(c.transpose_override.load(Ordering::Relaxed))
                } else {
                    None
                };
                (
                    c.plugin_id,
                    c.channel,
                    c.note_range,
                    c.event_filter,
                    transpose,
                )
            })
            .collect()
    };
    if specs.is_empty() {
        return;
    }
    // Stop the old threads and drop the core connections; the binding stays.
    let _ = disconnect_midi_filtered(Some(bus), None, None);
    for (plugin_id, channel, note_range, event_filter, transpose) in specs {
        midi_connect(
            bus.to_string(),
            plugin_id,
            channel,
            note_range,
            event_filter,
            transpose,
        );
    }
}

/// Bind `bus` to the real device `device` (already resolved to a port name) and
/// restart its subscriptions on the new device.
fn bind_virtual_midi_device(bus: &str, device: &str) {
    virtual_midi_devices()
        .lock()
        .unwrap()
        .bindings
        .insert(bus.to_string(), device.to_string());
    respawn_virtual_bus_subscriptions(bus);
    println!("virtual midi device {} connected to '{}'", bus, device);
}

/// Unbind `bus`: drop its subscriptions and its binding. Returns whether it was bound.
fn unbind_virtual_midi_device(bus: &str) -> bool {
    let was_bound = virtual_midi_devices()
        .lock()
        .unwrap()
        .bindings
        .remove(bus)
        .is_some();
    let _ = disconnect_midi_filtered(Some(bus), None, None);
    was_bound
}

fn scan_presets(dir: &PathBuf) {
    fn walk(dir: &PathBuf, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                    let ext = ext.to_lowercase();
                    if ext == "vstpreset" || ext == "fxp" || ext == "fxb" {
                        out.push(p);
                    }
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, &mut files);
    files.sort();
    if files.is_empty() {
        println!("(no preset files found)");
    } else {
        for f in files {
            println!("{}", f.display());
        }
    }
}

static OSC_STOP: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicBool>> =
    std::sync::OnceLock::new();
static OSC_THREAD: std::sync::OnceLock<std::sync::Mutex<Option<std::thread::JoinHandle<()>>>> =
    std::sync::OnceLock::new();

fn osc_stop() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    OSC_STOP
        .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
        .clone()
}
fn osc_thread_slot() -> &'static std::sync::Mutex<Option<std::thread::JoinHandle<()>>> {
    OSC_THREAD.get_or_init(|| std::sync::Mutex::new(None))
}

struct MidiConn {
    port: String,
    plugin_id: u32,
    channel: Option<u8>,
    note_range: Option<(u8, u8)>,
    event_filter: MidiEventFilter,
    transpose_override: std::sync::Arc<std::sync::atomic::AtomicI8>,
    has_transpose_override: std::sync::Arc<std::sync::atomic::AtomicBool>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: std::thread::JoinHandle<()>,
}

static MIDI_CONNECTIONS: std::sync::OnceLock<std::sync::Mutex<Vec<MidiConn>>> =
    std::sync::OnceLock::new();

fn midi_connections() -> &'static std::sync::Mutex<Vec<MidiConn>> {
    MIDI_CONNECTIONS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

fn resolve_midi_port_name(port: &str) -> String {
    if let Ok(idx) = port.parse::<usize>() {
        spaph_midi::list_input_ports()
            .ok()
            .and_then(|ps| ps.get(idx).cloned())
            .unwrap_or_else(|| port.to_string())
    } else {
        port.to_string()
    }
}

pub(crate) fn disconnect_all_midi() {
    let conns: Vec<MidiConn> = midi_connections().lock().unwrap().drain(..).collect();
    for c in conns {
        c.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = c.handle.join();
    }
    manager().lock().unwrap().clear_all_midi_connections();
}

fn disconnect_midi_filtered(
    port: Option<&str>,
    plugin_id: Option<u32>,
    channel: Option<u8>,
) -> std::result::Result<(), String> {
    let port_name = port.map(resolve_midi_port_name);
    let mut conns = midi_connections().lock().unwrap();
    let mut to_remove = Vec::new();
    for (i, c) in conns.iter().enumerate() {
        let port_ok = port_name.as_ref().map_or(true, |p| c.port == *p);
        let plugin_ok = plugin_id.map_or(true, |id| c.plugin_id == id);
        let channel_ok = channel.map_or(true, |ch| c.channel == Some(ch));
        if port_ok && plugin_ok && channel_ok {
            to_remove.push(i);
        }
    }
    if to_remove.is_empty() {
        return Err("no matching MIDI connection".to_string());
    }
    let mut removed = Vec::new();
    for &i in to_remove.iter().rev() {
        let c = conns.remove(i);
        c.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = c.handle.join();
        removed.push((c.plugin_id, c.port, c.channel));
    }
    drop(conns);
    let mut mgr = manager().lock().unwrap();
    for (pid, port, ch) in removed {
        mgr.remove_midi_connection(pid, &port, ch);
    }
    Ok(())
}

/// Unload one plugin: close its editor, disconnect its audio and MIDI, then drop it.
/// The manager lock must not be held by the caller, since the MIDI teardown takes it.
pub(crate) fn unload_plugin(id: u32) -> std::result::Result<(), String> {
    // The editor window uses the plugin, so close it first.
    close_editor_window(id);
    // MIDI threads keep feeding the plugin's queue until stopped; "no matching connection"
    // just means this plugin had no MIDI input.
    let _ = disconnect_midi_filtered(None, Some(id), None);
    {
        let mut mgr = manager().lock().unwrap();
        // Unloading also removes links where this plugin was a source.
        mgr.unload(id).map_err(|e| e.to_string())?;
    }
    spaph_audio::detach(id);
    sync_links();
    Ok(())
}

/// Push the current plugin links to the audio graph.
fn sync_links() {
    let links = manager().lock().unwrap().links();
    spaph_audio::set_links(&links);
}

/// Add plugin `id` to the audio graph without mixing it to the output (it only feeds others).
fn attach_to_graph(id: u32) {
    let handles = {
        let mgr = manager().lock().unwrap();
        (
            mgr.get_instance(id),
            mgr.get_gain_handle(id),
            mgr.get_midi_queue(id),
        )
    };
    if let (Some(inst), Some(gain), Some(queue)) = handles {
        let _ = spaph_audio::attach(id, inst, gain, queue, false);
    }
}

/// `plugin connect <src> <dst>`: validate in the manager, then add both ends to the graph.
fn connect_plugins(src: u32, dst: u32) -> std::result::Result<(), String> {
    manager()
        .lock()
        .unwrap()
        .connect(src, dst)
        .map_err(|e| e.to_string())?;
    attach_to_graph(src);
    attach_to_graph(dst);
    sync_links();
    Ok(())
}

/// `plugin disconnect <dst>`: remove the input link of `dst`.
fn disconnect_plugin(dst: u32) -> std::result::Result<(), String> {
    manager()
        .lock()
        .unwrap()
        .disconnect(dst)
        .map_err(|e| e.to_string())?;
    sync_links();
    Ok(())
}

/// `plugin unload all`: unload every plugin, reporting each failure.
fn unload_all_plugins() {
    if SCENE_MODE.load(std::sync::atomic::Ordering::Relaxed) {
        let ids: Vec<u32> = manager()
            .lock()
            .unwrap()
            .list()
            .iter()
            .filter(|p| p.armed)
            .map(|p| p.id)
            .collect();
        if ids.is_empty() {
            println!("no armed plugins to move to pool");
            return;
        }
        let mut moved = 0;
        for id in ids {
            // Drop MIDI subscriptions (threads + core connections); virtual-bus
            // bindings are rig state and are kept. Ignore "no matching connection".
            let _ = disconnect_midi_filtered(None, Some(id), None);
            let mut mgr = manager().lock().unwrap();
            if mgr.ready(id).is_ok() {
                moved += 1;
            }
            drop(mgr);
            let _ = spaph_audio::disarm(id);
            let _ = close_editor_window(id);
        }
        let mgr = manager().lock().unwrap();
        spaph_audio::set_links(&mgr.links());
        drop(mgr);
        println!("moved {} plugin(s) to pool", moved);
        return;
    }

    let ids: Vec<u32> = manager()
        .lock()
        .unwrap()
        .list()
        .iter()
        .map(|p| p.id)
        .collect();
    if ids.is_empty() {
        println!("no plugins to unload");
        manager().lock().unwrap().reset_next_id();
        return;
    }
    let mut unloaded = 0;
    for id in ids {
        match unload_plugin(id) {
            Ok(()) => unloaded += 1,
            Err(e) => cmd_err!("plugin {}: {}", id, e),
        }
    }
    println!("unloaded {} plugin(s)", unloaded);
    // Reset ids so a session loaded afterwards gets predictable 1-based ids.
    manager().lock().unwrap().reset_next_id();
}

pub(crate) fn disconnect_all_audio() {
    // Stop mixing to the device; plugins that are part of a link keep processing.
    spaph_audio::unmix_all();
}

fn disconnect_audio(plugin_id: Option<u32>) -> std::result::Result<(), String> {
    let armed = spaph_audio::active_ids();
    match plugin_id {
        Some(id) => {
            if !armed.contains(&id) {
                return Err(format!("plugin {} is not connected to audio", id));
            }
            let _ = spaph_audio::disarm(id);
            Ok(())
        }
        None => {
            disconnect_all_audio();
            Ok(())
        }
    }
}

static STDIN_STOP: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicBool>> =
    std::sync::OnceLock::new();
static STDIN_THREAD: std::sync::OnceLock<std::sync::Mutex<Option<std::thread::JoinHandle<()>>>> =
    std::sync::OnceLock::new();

fn stdin_stop() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    STDIN_STOP
        .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
        .clone()
}
fn stdin_thread_slot() -> &'static std::sync::Mutex<Option<std::thread::JoinHandle<()>>> {
    STDIN_THREAD.get_or_init(|| std::sync::Mutex::new(None))
}

// Saved terminal state, captured before rustyline puts the terminal in raw mode.
#[cfg(unix)]
static SAVED_TERM: std::sync::OnceLock<libc::termios> = std::sync::OnceLock::new();
#[cfg(windows)]
static SAVED_CONSOLE_MODE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();

fn save_terminal() {
    #[cfg(unix)]
    unsafe {
        if libc::isatty(0) != 0 {
            let mut t: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut t) == 0 {
                let _ = SAVED_TERM.set(t);
            }
        }
    }
    #[cfg(windows)]
    unsafe {
        use winapi::um::consoleapi::GetConsoleMode;
        use winapi::um::processenv::GetStdHandle;
        use winapi::um::winbase::STD_INPUT_HANDLE;
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(handle, &mut mode) != 0 {
            let _ = SAVED_CONSOLE_MODE.set(mode);
        }
    }
}

fn close_stdin() {
    #[cfg(unix)]
    unsafe {
        libc::close(0);
    }
    #[cfg(windows)]
    unsafe {
        use winapi::um::handleapi::CloseHandle;
        use winapi::um::processenv::GetStdHandle;
        use winapi::um::winbase::STD_INPUT_HANDLE;
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        CloseHandle(handle);
    }
}

fn restore_terminal() {
    #[cfg(unix)]
    unsafe {
        if libc::isatty(0) != 0 {
            if let Some(t) = SAVED_TERM.get() {
                libc::tcsetattr(0, libc::TCSANOW, t);
            } else {
                let _ = std::process::Command::new("stty").arg("sane").status();
            }
        }
    }
    #[cfg(windows)]
    unsafe {
        use winapi::um::consoleapi::SetConsoleMode;
        use winapi::um::processenv::GetStdHandle;
        use winapi::um::winbase::STD_INPUT_HANDLE;
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        if let Some(mode) = SAVED_CONSOLE_MODE.get() {
            SetConsoleMode(handle, *mode);
        }
    }
}

/// Interval between console-loop passes that service open editor windows (about 60 Hz).
const EDITOR_FRAME: std::time::Duration = std::time::Duration::from_millis(16);

/// The thread that owns the console. Plugins are loaded here, and their editor windows must be
/// created and serviced here too (VST3 in particular is bound to the thread that loaded it).
static CONSOLE_THREAD: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();

fn on_console_thread() -> bool {
    CONSOLE_THREAD
        .get()
        .map_or(false, |id| *id == std::thread::current().id())
}

/// An open editor window. Only ever touched on the console thread.
struct OpenEditor(Box<dyn spaph_plugin::EditorSession>);

// SAFETY: sessions are created, ticked and closed only on the console thread (enforced by
// `open_editor_window`); the mutex is only needed to reach the registry from a static.
unsafe impl Send for OpenEditor {}

static EDITORS: std::sync::OnceLock<Mutex<std::collections::HashMap<u32, OpenEditor>>> =
    std::sync::OnceLock::new();

fn editors() -> &'static Mutex<std::collections::HashMap<u32, OpenEditor>> {
    EDITORS.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// Open the editor window of plugin `pid`. Returns at once; the window is serviced by
/// `pump_editors` from the console loop, so the prompt, MIDI and audio keep running.
fn open_editor_window(pid: u32) -> std::result::Result<(), String> {
    if !on_console_thread() {
        return Err("plugin show/hide must be used from the console or a script".into());
    }
    if editors().lock().unwrap().contains_key(&pid) {
        // Idempotent: opening an already-open editor is a no-op.
        return Ok(());
    }
    let inst = manager()
        .lock()
        .unwrap()
        .get_instance(pid)
        .ok_or_else(|| format!("plugin {} not found", pid))?;
    // The instance lock is held only while the window is created, not while it is open.
    let session = inst
        .lock()
        .unwrap()
        .open_editor_session()
        .map_err(|e| e.to_string())?;
    editors().lock().unwrap().insert(pid, OpenEditor(session));
    Ok(())
}

/// Service every open editor window once. Windows the user has closed are released.
fn pump_editors() {
    let mut map = editors().lock().unwrap();
    let closed: Vec<u32> = map
        .iter_mut()
        .filter_map(|(id, e)| if e.0.tick() { None } else { Some(*id) })
        .collect();
    for id in closed {
        if let Some(e) = map.remove(&id) {
            e.0.close();
        }
    }
}

/// Close the editor window of plugin `pid`. Returns `false` if no window was open.
fn close_editor_window(pid: u32) -> bool {
    let entry = editors().lock().unwrap().remove(&pid);
    match entry {
        Some(e) => {
            e.0.close();
            true
        }
        None => false,
    }
}

/// Close every editor window (shutdown and disconnect). Only the console thread may do this;
/// from any other thread the windows are left open and are closed by the console later.
fn close_all_editor_windows() {
    if !on_console_thread() {
        return;
    }
    let all: Vec<OpenEditor> = editors().lock().unwrap().drain().map(|(_, e)| e).collect();
    for e in all {
        e.0.close();
    }
}

fn cleanup_connections() {
    tracing::debug!("shutdown: closing editor windows");
    close_all_editor_windows();
    tracing::debug!("shutdown: stopping audio");
    disconnect_all_audio();
    tracing::debug!("shutdown: stopping MIDI");
    disconnect_all_midi();
    tracing::debug!("shutdown: stopping OSC server");
    osc_stop().store(true, std::sync::atomic::Ordering::Relaxed);
    if let Some(h) = osc_thread_slot().lock().unwrap().take() {
        let _ = h.join();
    }
    stdin_stop().store(true, std::sync::atomic::Ordering::Relaxed);
    close_stdin();
    if let Some(h) = stdin_thread_slot().lock().unwrap().take() {
        let _ = h.join();
    }
    restore_terminal();
}

/// Seconds allowed for the whole shutdown (stop audio/MIDI/OSC, then unload plugins).
const SHUTDOWN_TIMEOUT_SECS: u64 = 6;

/// Stop everything and unload all plugins, then exit with `code`.
///
/// Runs on a helper thread with a timeout, so a plugin whose teardown hangs cannot freeze
/// the program: after the timeout a warning is printed and the process exits anyway.
fn shutdown(code: i32) -> ! {
    // Editor windows must be closed on the console thread that created them, so do it here
    // rather than inside the timed helper thread below.
    close_all_editor_windows();
    let finished = spaph_core::run_with_timeout(
        || {
            cleanup_connections();
            // Full stop: also drops plugins that were kept only for their links.
            spaph_audio::disarm_all();
            // Stop the output stream before the process exits. With ASIO the driver keeps its
            // callback running until the stream is dropped, which can block at exit.
            tracing::debug!("shutdown: stopping output stream");
            spaph_audio::stop_stream();
            tracing::debug!("shutdown: output stream stopped");
            let plugins = manager().lock().unwrap().take_all();
            tracing::debug!("shutdown: unloading {} plugin(s)", plugins.len());
            drop(plugins);
            tracing::debug!("shutdown: plugins unloaded");
        },
        std::time::Duration::from_secs(SHUTDOWN_TIMEOUT_SECS),
    );
    if finished {
        tracing::debug!("shutdown: complete");
    } else {
        eprintln!(
            "warning: shutdown did not finish within {}s (a plugin may be hung); forcing exit",
            SHUTDOWN_TIMEOUT_SECS
        );
    }
    std::process::exit(code);
}

pub(crate) fn run_line(line: &str) -> bool {
    let parts = split_args(line);
    if parts.is_empty() {
        return true;
    }
    match parts[0].as_str() {
        "help" => {
            let topic = parts.get(1).map(String::as_str);
            match topic {
                None => print_help(),
                Some("all") => print_help_all(),
                Some("plugin" | "plugins") => print_help_plugin(),
                Some("midi") => print_help_midi(),
                Some("audio") => print_help_audio(),
                Some("backing") => print_help_backing(),
                Some("session") => print_help_session(),
                Some("disconnect") => print_help_disconnect(),
                Some("exec") => print_help_exec(),
                Some(other) => {
                    cmd_err!(
                        "unknown help topic: {} (try: plugin, midi, audio, backing, session, disconnect, exec, all)",
                        other
                    );
                }
            }
        }
        "plugin" => {
            if parts.len() < 2 {
                cmd_err!(
                    "usage: plugin <load|list|unload|show|hide|connect|disconnect|preset|param|volume> ..."
                );
            } else {
                match parts[1].as_str() {
                    "load" => {
                        // plugin load <path>[,<class>] [as <name>] [auto]
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin load <path>[,<class>] [as <name>] [auto]");
                        } else {
                            let raw = parts[2].as_str();
                            let (path_str, class_id) = match raw.split_once(',') {
                                Some((p, c)) => (p, Some(c.to_string())),
                                None => (raw, None),
                            };
                            let path = PathBuf::from(path_str);
                            let mut alias: Option<String> = None;
                            let mut auto = false;
                            let mut i = 3;
                            let mut usage_error = false;
                            while i < parts.len() {
                                match parts[i].as_str() {
                                    "as" => {
                                        if i + 1 < parts.len() {
                                            alias = Some(parts[i + 1].clone());
                                            i += 2;
                                        } else {
                                            usage_error = true;
                                            break;
                                        }
                                    }
                                    "auto" => {
                                        auto = true;
                                        i += 1;
                                    }
                                    _ => {
                                        usage_error = true;
                                        break;
                                    }
                                }
                            }
                            if usage_error {
                                cmd_err!("usage: plugin load <path>[,<class>] [as <name>] [auto]");
                            } else if let Err(e) =
                                load_plugin(&path, class_id.as_deref(), alias.as_deref(), auto)
                            {
                                cmd_err!("error: {}", e);
                            }
                        }
                    }
                    "classes" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin classes <path>");
                        } else {
                            let path = resolve_against_working_dir(Path::new(&parts[2]));
                            match spaph_vst3::list_classes(&path) {
                                Ok(classes) => {
                                    println!("{} classes:", classes.len());
                                    for (name, cid) in classes {
                                        println!("  {}  ({})", name, cid);
                                    }
                                }
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        }
                    }
                    "scan" => {
                        if let Err(e) = scan_plugins() {
                            cmd_err!("error: {}", e);
                        }
                    }
                    "available" => {
                        let pattern = parts.get(2).map(|s| s.as_str());
                        if let Err(e) = list_available(pattern) {
                            cmd_err!("error: {}", e);
                        }
                    }
                    "fav" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin fav <add|remove|list> ...");
                        } else {
                            match parts[2].as_str() {
                                "add" => {
                                    if parts.len() < 4 {
                                        cmd_err!("usage: plugin fav add <name-or-path>");
                                    } else if let Err(e) = fav_add(&parts[3]) {
                                        cmd_err!("error: {}", e);
                                    }
                                }
                                "remove" => {
                                    if parts.len() < 4 {
                                        cmd_err!("usage: plugin fav remove <name-or-path>");
                                    } else if let Err(e) = fav_remove(&parts[3]) {
                                        cmd_err!("error: {}", e);
                                    }
                                }
                                "list" => {
                                    if let Err(e) = fav_list() {
                                        cmd_err!("error: {}", e);
                                    }
                                }
                                _ => cmd_err!("usage: plugin fav <add|remove|list>"),
                            }
                        }
                    }
                    "list" => {
                        let sub = parts.get(2).map(|s| s.as_str());
                        let pattern = parts.get(3).map(|s| s.as_str());
                        if sub == Some("fav") {
                            if let Err(e) = fav_list() {
                                cmd_err!("error: {}", e);
                            }
                        } else if sub == Some("avail") {
                            if let Err(e) = list_available(pattern) {
                                cmd_err!("error: {}", e);
                            }
                        } else if sub == Some("pool") {
                            let mgr = manager().lock().unwrap();
                            let list = mgr.list_pool();
                            drop(mgr);
                            if list.is_empty() {
                                println!("(no pooled plugins)");
                            } else {
                                for p in list {
                                    println!("  #{} {}", p.id, p.name);
                                }
                            }
                        } else if sub == Some("all") {
                            let mgr = manager().lock().unwrap();
                            let list = mgr.list();
                            drop(mgr);
                            if list.is_empty() {
                                println!("(no plugins loaded)");
                            } else {
                                for p in list {
                                    println!("  #{} {}{}", p.id, p.name, if p.armed { " (armed)" } else { " (pool)" });
                                }
                            }
                        } else if sub.is_none() || sub == Some("armed") {
                            let mgr = manager().lock().unwrap();
                            let list: Vec<_> = mgr.list().into_iter().filter(|p| p.armed).collect();
                            // snapshot midi connections and audio armed status
                            let midi_info: Vec<(u32, Vec<spaph_core::MidiConnection>)> = list
                                .iter()
                                .map(|p| (p.id, mgr.midi_connections(p.id)))
                                .collect();
                            let audio_armed = spaph_audio::active_ids();
                            drop(mgr);
                            if list.is_empty() {
                                println!("(no armed plugins)");
                            } else {
                                for p in list {
                                    let midi = midi_info
                                        .iter()
                                        .find(|(id, _)| *id == p.id)
                                        .map(|(_, c)| c.clone())
                                        .unwrap_or_default();
                                    let midi_str = if midi.is_empty() {
                                        "none".to_string()
                                    } else {
                                        midi.iter()
                                            .map(|c| {
                                                let mut s = format!("{}", c.port);
                                                if let Some(ch) = c.channel {
                                                    s.push_str(&format!(" (ch{})", ch));
                                                } else {
                                                    s.push_str(" (all)");
                                                }
                                                if let Some((lo, hi)) = c.note_range {
                                                    s.push_str(&format!(
                                                        " notes {}-{}",
                                                        note_name(lo),
                                                        note_name(hi)
                                                    ));
                                                }
                                                match c.event_filter {
                                                    MidiEventFilter::NotesOnly => {
                                                        s.push_str(" NOCC")
                                                    }
                                                    MidiEventFilter::CcOnly => s.push_str(" CC"),
                                                    MidiEventFilter::All => {}
                                                }
                                                s
                                            })
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    };
                                    let audio_str = if audio_armed.contains(&p.id) {
                                        spaph_audio::device_name(spaph_audio::get_device_index())
                                            .unwrap_or_else(|| "default".to_string())
                                    } else {
                                        "no".to_string()
                                    };
                                    let alias_str = p
                                        .alias
                                        .as_ref()
                                        .map(|a| format!(" as {}", a))
                                        .unwrap_or_default();
                                    let input_str = p
                                        .input_from
                                        .map(|s| format!(" | input: #{}", s))
                                        .unwrap_or_default();
                                    println!(
                                        "  #{}{} {} ({:?}) - {} params{} | midi: {} | audio: {}",
                                        p.id,
                                        alias_str,
                                        p.name,
                                        p.format,
                                        p.num_params,
                                        input_str,
                                        midi_str,
                                        audio_str
                                    );
                                }
                            }
                        }
                    }
                    "connect" => {
                        // plugin connect <source> <target>
                        if parts.len() != 4 {
                            cmd_err!("usage: plugin connect <source> <target>");
                        } else {
                            match (resolve_plugin_arg(&parts[2]), resolve_plugin_arg(&parts[3])) {
                                (Some(src), Some(dst)) => match connect_plugins(src, dst) {
                                    Ok(()) => println!("plugin {} feeds plugin {}", src, dst),
                                    Err(e) => cmd_err!("error: {}", e),
                                },
                                _ => cmd_err!("invalid plugin id or alias"),
                            }
                        }
                    }
                    "disconnect" => {
                        // plugin disconnect <target>
                        if parts.len() != 3 {
                            cmd_err!("usage: plugin disconnect <target>");
                        } else if let Some(dst) = resolve_plugin_arg(&parts[2]) {
                            match disconnect_plugin(dst) {
                                Ok(()) => println!("plugin {} input disconnected", dst),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "unload" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin unload <plugin_id|all>");
                        } else if parts[2] == "all" {
                            unload_all_plugins();
                        } else if let Some(id) = resolve_plugin_arg(&parts[2]) {
                            match unload_plugin(id) {
                                Ok(()) => println!("unloaded {}", id),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "show" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin show <plugin_id>");
                        } else if let Some(pid) = resolve_plugin_arg(&parts[2]) {
                            match open_editor_window(pid) {
                                Ok(()) => println!(
                                    "editor opened for plugin {} (plugin hide {} closes it)",
                                    pid, pid
                                ),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "hide" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin hide <plugin_id>");
                        } else if let Some(pid) = resolve_plugin_arg(&parts[2]) {
                            if close_editor_window(pid) {
                                println!("editor closed for plugin {}", pid);
                            } else if manager().lock().unwrap().get_instance(pid).is_some() {
                                cmd_err!("plugin {} has no open editor", pid);
                            } else {
                                cmd_err!("plugin {} not found", pid);
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "arm" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin arm <plugin_id> [as <alias>]");
                        } else if let Some(pid) = resolve_plugin_arg(&parts[2]) {
                            let alias = if parts.len() >= 5 && parts[3] == "as" {
                                Some(parts[4].as_str())
                            } else {
                                None
                            };
                            let mut mgr = manager().lock().unwrap();
                            match mgr.arm(pid, alias) {
                                Ok(()) => {
                                    drop(mgr);
                                    println!("plugin {} armed", pid);
                                }
                                Err(e) => {
                                    drop(mgr);
                                    cmd_err!("error: {}", e);
                                }
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "ready" => {
                        // plugin ready <plugin_id> [show]
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin ready <plugin_id> [show]");
                        } else if let Some(pid) = resolve_plugin_arg(&parts[2]) {
                            let keep_editor = parts.get(3).map(|s| s == "show").unwrap_or(false);
                            let mut mgr = manager().lock().unwrap();
                            match mgr.ready(pid) {
                                Ok(()) => {
                                    // clear audio and plugin-to-plugin links involving this plugin
                                    let links = mgr.links();
                                    let filtered: Vec<(u32, u32)> = links
                                        .into_iter()
                                        .filter(|(t, s)| *t != pid && *s != pid)
                                        .collect();
                                    drop(mgr);
                                    let _ = spaph_audio::disarm(pid);
                                    spaph_audio::set_links(&filtered);
                                    if !keep_editor {
                                        let _ = close_editor_window(pid);
                                    } else {
                                        let _ = open_editor_window(pid);
                                    }
                                    println!("plugin {} ready", pid);
                                }
                                Err(e) => {
                                    drop(mgr);
                                    cmd_err!("error: {}", e);
                                }
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "toggle" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin toggle <plugin_id> [armed|ready]");
                        } else if let Some(pid) = resolve_plugin_arg(&parts[2]) {
                            let target = parts.get(3).map(|s| s.as_str()).unwrap_or("ready");
                            let mut mgr = manager().lock().unwrap();
                            let _is_armed = mgr.list().iter().any(|p| p.id == pid && p.armed);
                            let res = if target == "armed" {
                                mgr.arm(pid, None)
                            } else {
                                mgr.ready(pid)
                            };
                            match res {
                                Ok(()) => {
                                    let links = mgr.links();
                                    drop(mgr);
                                    if target != "armed" {
                                        let filtered: Vec<(u32, u32)> = links
                                            .into_iter()
                                            .filter(|(t, s)| *t != pid && *s != pid)
                                            .collect();
                                        let _ = spaph_audio::disarm(pid);
                                        spaph_audio::set_links(&filtered);
                                        let _ = close_editor_window(pid);
                                    }
                                    println!("plugin {} {}", pid, target);
                                }
                                Err(e) => {
                                    drop(mgr);
                                    cmd_err!("error: {}", e);
                                }
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "preset" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin preset <list|select|scan|load|save> ...");
                        } else {
                            match parts[2].as_str() {
                                "list" => {
                                    if parts.len() < 4 {
                                        cmd_err!("usage: plugin preset list <plugin_id>");
                                    } else if let Some(pid) = resolve_plugin_arg(&parts[3]) {
                                        let mgr = manager().lock().unwrap();
                                        match mgr.list_presets(pid) {
                                            Ok(ps) => {
                                                if ps.is_empty() {
                                                    println!("(no presets)");
                                                } else {
                                                    for (i, name) in ps.iter().enumerate() {
                                                        println!("  [{}] {}", i + 1, name);
                                                    }
                                                }
                                            }
                                            Err(e) => cmd_err!("error: {}", e),
                                        }
                                    } else {
                                        cmd_err!("invalid plugin id or alias");
                                    }
                                }
                                "select" => {
                                    // plugin preset select <plugin_id> <preset_id>
                                    // rebuild a pseudo-parts for parse_select_args compatibility is awkward; parse directly:
                                    if parts.len() < 5 {
                                        cmd_err!(
                                            "usage: plugin preset select <plugin_id> <preset_id>"
                                        );
                                    } else if let (Some(pid), Ok(preset)) =
                                        (resolve_plugin_arg(&parts[3]), parts[4].parse::<u32>())
                                    {
                                        if preset == 0 {
                                            cmd_err!("preset id must be >= 1");
                                        } else {
                                            let mut mgr = manager().lock().unwrap();
                                            match mgr.select_preset(pid, (preset - 1) as usize) {
                                                Ok(_) => {
                                                    let name = mgr
                                                        .list_presets(pid)
                                                        .ok()
                                                        .and_then(|ps| {
                                                            ps.get((preset - 1) as usize).cloned()
                                                        })
                                                        .unwrap_or_default();
                                                    println!(
                                                        "selected preset {} for plugin {}: {}",
                                                        preset, pid, name
                                                    );
                                                }
                                                Err(e) => cmd_err!("error: {}", e),
                                            }
                                        }
                                    } else {
                                        cmd_err!("invalid ids");
                                    }
                                }
                                "scan" => {
                                    if parts.len() < 4 {
                                        cmd_err!("usage: plugin preset scan <dir>");
                                    } else {
                                        let dir = resolve_against_working_dir(Path::new(&parts[3]));
                                        scan_presets(&dir);
                                    }
                                }
                                "load" => {
                                    if parts.len() < 5 {
                                        cmd_err!("usage: plugin preset load <plugin_id> <file>");
                                    } else if let Some(pid) = resolve_plugin_arg(&parts[3]) {
                                        let file =
                                            resolve_relative_to_script(&PathBuf::from(&parts[4]));
                                        let file = resolve_against_working_dir(&file);
                                        let mgr = manager().lock().unwrap();
                                        let inst = mgr.get_instance(pid);
                                        drop(mgr);
                                        if let Some(inst) = inst {
                                            let mut inst = inst.lock().unwrap();
                                            match inst.load_preset_file(&file) {
                                                Ok(_) => {
                                                    println!("loaded preset {}", file.display())
                                                }
                                                Err(e) => cmd_err!("error: {}", e),
                                            }
                                        } else {
                                            cmd_err!("plugin {} not found", pid);
                                        }
                                    } else {
                                        cmd_err!("invalid plugin id or alias");
                                    }
                                }
                                "save" => {
                                    if parts.len() < 5 {
                                        cmd_err!("usage: plugin preset save <plugin_id> <file>");
                                    } else if let Some(pid) = resolve_plugin_arg(&parts[3]) {
                                        let file = resolve_against_working_dir(Path::new(&parts[4]));
                                        let mgr = manager().lock().unwrap();
                                        let inst = mgr.get_instance(pid);
                                        drop(mgr);
                                        if let Some(inst) = inst {
                                            let inst = inst.lock().unwrap();
                                            match inst.save_preset_file(&file) {
                                                Ok(_) => {
                                                    println!("saved preset {}", file.display())
                                                }
                                                Err(e) => cmd_err!("error: {}", e),
                                            }
                                        } else {
                                            cmd_err!("plugin {} not found", pid);
                                        }
                                    } else {
                                        cmd_err!("invalid plugin id or alias");
                                    }
                                }
                                other => cmd_err!("unknown preset action: {}", other),
                            }
                        }
                    }
                    "param" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: plugin param <list|get|set> ...");
                        } else {
                            match parts[2].as_str() {
                                "list" => {
                                    if parts.len() < 4 {
                                        cmd_err!("usage: plugin param list <plugin_id>");
                                    } else if let Some(pid) = resolve_plugin_arg(&parts[3]) {
                                        let mgr = manager().lock().unwrap();
                                        let inst = mgr.get_instance(pid);
                                        drop(mgr);
                                        if let Some(inst) = inst {
                                            let inst = inst.lock().unwrap();
                                            let info = inst.info();
                                            for p in &info.params {
                                                let val = inst.get_param(p.index);
                                                let name = inst.param_name(p.index);
                                                println!(
                                                    "  [{}] {} = {:.4} (range {}..{})",
                                                    p.index, name, val, p.min, p.max
                                                );
                                            }
                                        } else {
                                            cmd_err!("plugin {} not found", pid);
                                        }
                                    } else {
                                        cmd_err!("invalid plugin id or alias");
                                    }
                                }
                                "get" => {
                                    if parts.len() < 5 {
                                        cmd_err!("usage: plugin param get <plugin_id> <index>");
                                    } else if let (Some(pid), Ok(idx)) =
                                        (resolve_plugin_arg(&parts[3]), parts[4].parse::<u32>())
                                    {
                                        let mgr = manager().lock().unwrap();
                                        let inst = mgr.get_instance(pid);
                                        drop(mgr);
                                        if let Some(inst) = inst {
                                            let inst = inst.lock().unwrap();
                                            let val = inst.get_param(idx);
                                            println!("{}", val);
                                        } else {
                                            cmd_err!("plugin {} not found", pid);
                                        }
                                    } else {
                                        cmd_err!("invalid ids");
                                    }
                                }
                                "set" => {
                                    if parts.len() < 6 {
                                        cmd_err!(
                                            "usage: plugin param set <plugin_id> <index> <value>"
                                        );
                                    } else if let (Some(pid), Ok(idx), Ok(val)) = (
                                        resolve_plugin_arg(&parts[3]),
                                        parts[4].parse::<u32>(),
                                        parts[5].parse::<f32>(),
                                    ) {
                                        let mgr = manager().lock().unwrap();
                                        let inst = mgr.get_instance(pid);
                                        drop(mgr);
                                        if let Some(inst) = inst {
                                            let mut inst = inst.lock().unwrap();
                                            inst.set_param(idx, val as f64);
                                            println!(
                                                "set param {} = {} for plugin {}",
                                                idx, val, pid
                                            );
                                        } else {
                                            cmd_err!("plugin {} not found", pid);
                                        }
                                    } else {
                                        cmd_err!("invalid args");
                                    }
                                }
                                other => cmd_err!("unknown param action: {}", other),
                            }
                        }
                    }
                    "gain" => {
                        if parts.len() < 4 {
                            cmd_err!("usage: plugin gain <plugin_id> <level>");
                        } else if let (Some(pid), Ok(level)) =
                            (resolve_plugin_arg(&parts[2]), parts[3].parse::<f32>())
                        {
                            let mgr = manager().lock().unwrap();
                            match mgr.set_gain(pid, level) {
                                Ok(_) => println!("volume set to {} for plugin {}", level, pid),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        } else {
                            cmd_err!("usage: plugin gain <plugin_id> <level>");
                        }
                    }
                    other => cmd_err!("unknown plugin action: {}", other),
                }
            }
        }
        "midi" => {
            if parts.len() < 2 {
                cmd_err!("usage: midi <list|listen|connect|disconnect|device|stats|transpose> ...");
            } else {
                match parts[1].as_str() {
                    "list" => {
                        print_virtual_midi_devices();
                        println!("midi input ports:");
                        match spaph_midi::list_input_ports() {
                            Ok(ps) => {
                                if ps.is_empty() {
                                    println!("(no midi input ports)");
                                }
                                for (i, p) in ps.iter().enumerate() {
                                    println!("  [{}] {}", i, p);
                                }
                            }
                            Err(e) => cmd_err!("error: {}", e),
                        }
                    }
                    "listen" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: midi listen <virtual-device> [midi_channel]");
                        } else {
                            let ch = if parts.len() >= 4 {
                                match parse_midi_channel(&parts[3]) {
                                    Ok(c) => Some(c),
                                    Err(e) => {
                                        cmd_err!("{}", e);
                                        None
                                    }
                                }
                            } else {
                                None
                            };
                            // if parse failed, ch is None but we already errored; skip
                            if parts.len() >= 4 && ch.is_none() {
                                // error already reported
                            } else if IN_SCRIPT.load(Ordering::Relaxed)
                                || IN_OSC.load(Ordering::Relaxed)
                            {
                                eprintln!(
                                    "warning: 'midi listen' is interactive only; skipped in script or over OSC"
                                );
                            } else {
                                match virtual_midi_bound_device(&parts[2]) {
                                    Ok(device) => midi_listen(&device, ch),
                                    Err(e) => cmd_err!("{}", e),
                                }
                            }
                        }
                    }
                    "connect" => {
                        if parts.len() < 4 {
                            cmd_err!(
                                "usage: midi connect <virtual-device> <plugin> [only <range>] [channel] [NOCC|CC|ALL]"
                            );
                        } else if let Some(pid) = resolve_plugin_arg(&parts[3]) {
                            let mut channel: Option<u8> = None;
                            let mut note_range: Option<(u8, u8)> = None;
                            let mut event_filter = MidiEventFilter::All;
                            let mut transpose: Option<i8> = None;
                            let mut parse_error = false;
                            let mut i = 4;
                            // Fixed order: only <range>, then channel, then event filter.
                            if i < parts.len() && parts[i] == "only" {
                                if i + 1 >= parts.len() {
                                    parse_error = true;
                                } else {
                                    match parse_note_range(&parts[i + 1]) {
                                        Some(r) => {
                                            note_range = Some(r);
                                            i += 2;
                                        }
                                        None => parse_error = true,
                                    }
                                }
                            }
                            if !parse_error && i < parts.len() {
                                let tok = parts[i].as_str();
                                if tok == "transpose" {
                                    // handled below
                                } else if tok != "NOCC" && tok != "CC" && tok != "ALL" {
                                    match parse_midi_channel(tok) {
                                        Ok(c) => {
                                            channel = Some(c);
                                            i += 1;
                                        }
                                        Err(_) => parse_error = true,
                                    }
                                }
                            }
                            if !parse_error && i < parts.len() {
                                match parts[i].as_str() {
                                    "NOCC" => {
                                        event_filter = MidiEventFilter::NotesOnly;
                                        i += 1;
                                    }
                                    "CC" => {
                                        event_filter = MidiEventFilter::CcOnly;
                                        i += 1;
                                    }
                                    "ALL" => {
                                        event_filter = MidiEventFilter::All;
                                        i += 1;
                                    }
                                    "transpose" => {
                                        // handled below
                                    }
                                    _ => parse_error = true,
                                }
                            }
                            if !parse_error && i < parts.len() {
                                if parts[i] == "transpose" {
                                    if i + 1 >= parts.len() {
                                        parse_error = true;
                                    } else {
                                        match parts[i + 1].parse::<i8>() {
                                            Ok(v) => {
                                                transpose = Some(v);
                                                i += 2;
                                            }
                                            Err(_) => parse_error = true,
                                        }
                                    }
                                } else {
                                    parse_error = true;
                                }
                            }
                            if !parse_error && i != parts.len() {
                                parse_error = true;
                            }
                            if parse_error {
                                cmd_err!(
                                    "usage: midi connect <virtual-device> <plugin> [only <range>] [channel] [NOCC|CC|ALL] [transpose <offset>]"
                                );
                            } else {
                                midi_connect(
                                    parts[2].clone(),
                                    pid,
                                    channel,
                                    note_range,
                                    event_filter,
                                    transpose,
                                );
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "stats" => {
                        if parts.len() >= 3 && parts[2] == "reset" {
                            spaph_audio::midi_stats::reset();
                            println!("midi stats reset");
                        } else {
                            let s = spaph_audio::midi_stats::snapshot();
                            println!("midi events (all connections, since start or last reset):");
                            println!("  received  {:>10}  from input ports", s.received);
                            println!("  filtered  {:>10}  rejected by channel filter", s.filtered);
                            println!("  queued    {:>10}  waiting for a plugin", s.queued);
                            println!("  delivered {:>10}  handed to plugins", s.delivered);
                            println!(
                                "  deferred  {:>10}  audio blocks that waited for a busy plugin",
                                s.deferred
                            );
                            println!(
                                "  pending   {:>10}  queued but not yet delivered",
                                s.queued.saturating_sub(s.delivered)
                            );
                            println!("  note-on   {:>10}  delivered", s.note_on);
                            println!("  note-off  {:>10}  delivered", s.note_off);
                            println!(
                                "  held      {:>10}  note-on minus note-off (0 when all keys are released)",
                                s.note_on as i64 - s.note_off as i64
                            );
                        }
                    }
                    "transpose" => {
                        if parts.len() == 2 {
                            println!("midi transpose: {}", MIDI_TRANSPOSE.load(Ordering::Relaxed));
                        } else if parts.len() == 3 {
                            if let Ok(offset) = parts[2].parse::<i8>() {
                                MIDI_TRANSPOSE.store(offset, Ordering::Relaxed);
                                println!("midi transpose set to {}", offset);
                            } else {
                                cmd_err!("usage: midi transpose <offset>");
                            }
                        } else {
                            cmd_err!("usage: midi transpose [<offset>]");
                        }
                    }
                    "device" => {
                        if parts.len() == 2 {
                            // midi device -> show the configured virtual buses and their bindings
                            print_virtual_midi_devices();
                        } else {
                            let bus = &parts[2];
                            if let Err(e) = validate_virtual_midi_device(bus) {
                                cmd_err!("{}", e);
                            } else if parts.len() == 3 {
                                // midi device <bus> -> disconnect the bus from its device
                                if unbind_virtual_midi_device(bus) {
                                    println!("virtual midi device {} disconnected", bus);
                                } else {
                                    println!(
                                        "virtual midi device {} is not connected to a device",
                                        bus
                                    );
                                }
                            } else {
                                // midi device <bus> <device...> -> bind (rest of line, like `audio device`)
                                let token = parts[3..].join(" ");
                                match spaph_midi::list_input_ports() {
                                    Ok(names) => match resolve_midi_device_token(&token, &names) {
                                        Ok(name) => bind_virtual_midi_device(bus, &name),
                                        Err(e) => cmd_err!("{}", e),
                                    },
                                    Err(e) => cmd_err!("error: {}", e),
                                }
                            }
                        }
                    }
                    "disconnect" => {
                        if parts.len() == 2 {
                            // midi disconnect (no args) -> disconnect all MIDI (bindings are kept)
                            disconnect_all_midi();
                            println!("midi disconnected");
                        } else if parts.len() == 4 {
                            // midi disconnect <virtual-device> <id>
                            let port = &parts[2];
                            if let Err(e) = validate_virtual_midi_device(port) {
                                cmd_err!("{}", e);
                                return true;
                            }
                            let pid: u32 = match resolve_plugin_arg(&parts[3]) {
                                Some(v) => v,
                                None => {
                                    cmd_err!("invalid plugin id or alias");
                                    return true;
                                }
                            };
                            match disconnect_midi_filtered(Some(port), Some(pid), None) {
                                Ok(_) => println!("midi disconnected"),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        } else if parts.len() == 5 {
                            // midi disconnect <virtual-device> <id> <channel>
                            let port = &parts[2];
                            if let Err(e) = validate_virtual_midi_device(port) {
                                cmd_err!("{}", e);
                                return true;
                            }
                            let pid: u32 = match resolve_plugin_arg(&parts[3]) {
                                Some(v) => v,
                                None => {
                                    cmd_err!("invalid plugin id or alias");
                                    return true;
                                }
                            };
                            let ch = match parse_midi_channel(&parts[4]) {
                                Ok(c) => c,
                                Err(e) => {
                                    cmd_err!("{}", e);
                                    return true;
                                }
                            };
                            match disconnect_midi_filtered(Some(port), Some(pid), Some(ch)) {
                                Ok(_) => println!("midi disconnected"),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        } else {
                            cmd_err!(
                                "usage: midi disconnect [<virtual-device> <plugin_id> [channel]]"
                            );
                        }
                    }
                    other => cmd_err!("unknown midi action: {}", other),
                }
            }
        }
        "audio" => {
            if parts.len() < 2 {
                cmd_err!("usage: audio <list|connect|disconnect|device> ...");
            } else {
                match parts[1].as_str() {
                    "list" => match spaph_audio::list_devices() {
                        Ok(devs) => {
                            if devs.is_empty() {
                                println!("(no audio output devices)");
                            }
                            for (i, d) in devs.iter().enumerate() {
                                println!("  [{}] {}", i, d);
                            }
                        }
                        Err(e) => cmd_err!("error: {}", e),
                    },
                    "connect" => {
                        if parts.len() != 3 {
                            cmd_err!("usage: audio connect <plugin_id>");
                        } else if let Some(pid) = resolve_plugin_arg(&parts[2]) {
                            let mgr = manager().lock().unwrap();
                            let inst = mgr.get_instance(pid);
                            let q = mgr.get_midi_queue(pid);
                            let gain = mgr.get_gain_handle(pid);
                            drop(mgr);
                            let defaults = audio_defaults().lock().unwrap();
                            let dev_idx = defaults.device_index;
                            drop(defaults);
                            match (inst, q, gain) {
                                (Some(inst), Some(q), Some(gain)) => {
                                    if let Err(e) = spaph_audio::set_output_device(dev_idx) {
                                        cmd_err!("error: {}", e);
                                    } else {
                                        match spaph_audio::arm(pid, inst, gain, q) {
                                            Ok(_) => {
                                                let dev_name = match dev_idx {
                                                    Some(i) => spaph_audio::device_name(Some(i))
                                                        .unwrap_or_else(|| format!("device {}", i)),
                                                    None => "default".to_string(),
                                                };
                                                // Armed state is tracked by spaph_audio (active_ids); no manager update needed.
                                                println!(
                                                    "audio connected for plugin {} on '{}'",
                                                    pid, dev_name
                                                );
                                            }
                                            Err(e) => cmd_err!("error: {}", e),
                                        }
                                    }
                                }
                                _ => cmd_err!("plugin {} not found", pid),
                            }
                        } else {
                            cmd_err!("invalid plugin id or alias");
                        }
                    }
                    "device" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: audio device <name|index>");
                        } else {
                            let token = parts[2..].join(" ");
                            match resolve_device_arg(&token) {
                                Ok(idx) => {
                                    if let Err(e) = spaph_audio::set_output_device(Some(idx)) {
                                        cmd_err!("error: {}", e);
                                    } else {
                                        let mut d = audio_defaults().lock().unwrap();
                                        d.device_index = Some(idx);
                                        drop(d);
                                        let name = spaph_audio::device_name(Some(idx))
                                            .unwrap_or_else(|| format!("device {}", idx));
                                        println!("audio output device set to '{}'", name);
                                    }
                                }
                                Err(e) => cmd_err!("{}", e),
                            }
                        }
                    }
                    "master" => {
                        if parts.len() == 3 {
                            if let Ok(level) = parts[2].parse::<f32>() {
                                spaph_audio::set_master_gain(level);
                                println!("master volume set to {}", level);
                            } else {
                                cmd_err!("usage: audio master <level>");
                            }
                        } else {
                            cmd_err!("usage: audio master <level>");
                        }
                    }
                    "disconnect" => {
                        if parts.len() > 3 {
                            cmd_err!("usage: audio disconnect [plugin_id]");
                        } else {
                            let pid = if parts.len() >= 3 {
                                match resolve_plugin_arg(&parts[2]) {
                                    Some(v) => Some(v),
                                    None => {
                                        cmd_err!("invalid plugin id or alias");
                                        return true;
                                    }
                                }
                            } else {
                                None
                            };
                            match disconnect_audio(pid) {
                                Ok(_) => println!("audio disconnected"),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        }
                    }
                    other => cmd_err!("unknown audio action: {}", other),
                }
            }
        }
        "disconnect" => {
            if parts.len() == 1 {
                disconnect_all_audio();
                disconnect_all_midi();
                println!("disconnected");
            } else {
                match parts[1].as_str() {
                    "all" => {
                        disconnect_all_audio();
                        disconnect_all_midi();
                        println!("disconnected");
                    }
                    "audio" => {
                        disconnect_all_audio();
                        println!("audio disconnected");
                    }
                    "midi" => {
                        disconnect_all_midi();
                        println!("midi disconnected");
                    }
                    other => cmd_err!("usage: disconnect <all|audio|midi> (got '{}')", other),
                }
            }
        }
        "backend" => {
            if parts.len() >= 2 && parts[1] == "list" {
                for (name, avail, current) in spaph_audio::backend_list() {
                    let mark = if current { " (current)" } else { "" };
                    let status = if avail { "available" } else { "unavailable" };
                    println!("  {}  {}{}", name, status, mark);
                }
            } else {
                cmd_err!("usage: backend list");
            }
        }
        "exec" => {
            if parts.len() < 2 {
                cmd_err!("usage: exec <script>");
            } else if LOAD_DEPTH.load(Ordering::Relaxed) >= MAX_LOAD_DEPTH {
                cmd_err!("exec: scripts nested too deep (max {})", MAX_LOAD_DEPTH);
            } else {
                match spaph_config::parse_param_args(&parts[2..]) {
                    Err(e) => cmd_err!("exec {}: {}", parts[1], e),
                    Ok(params) => {
                        let base = CONFIG_DIR.get().and_then(|d| d.as_deref());
                        // exec only works with an explicit script filename (no session/directory resolution).
                        let script_path = if Path::new(&parts[1]).is_absolute() {
    PathBuf::from(&parts[1])
} else {
    // exec resolves relative to the current script's dir (if any) or the config dir,
    // NOT the working dir — scripts are authored relative to the config/script location.
    resolve_relative_to_script(Path::new(&parts[1]))
};
                        let cfg = spaph_config::Config {
                            script: Some(script_path),
                            ..Default::default()
                        };
                        match spaph_config::resolve_script(&cfg, base) {
                            Some(path) => {
                                LOAD_DEPTH.fetch_add(1, Ordering::Relaxed);
                                let result = run_script(&path, &params);
                                LOAD_DEPTH.fetch_sub(1, Ordering::Relaxed);
                                // A failing line in the executed script is an error of this command too,
                                // so the calling script stops as well.
                                if let Err(msg) = result {
                                    cmd_err!("exec {}: {}", parts[1], msg);
                                }
                            }
                            None => cmd_err!("usage: exec <script>"),
                        }
                    }
                }
            }
        }
        "scene" => {
            if parts.len() < 2 {
                cmd_err!("usage: scene <start|end|list> ...");
            } else {
                match parts[1].as_str() {
                    "start" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: scene start <manifest>");
                        } else {
                            let manifest = resolve_against_working_dir(Path::new(&parts[2]));
                            match scene_start(&manifest) {
                                Ok(()) => println!("scene started"),
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        }
                    }
                    "end" => {
                        scene_end();
                        println!("scene ended");
                    }
                    "list" => {
                        let sessions = SCENE_SESSIONS.lock().unwrap();
                        if sessions.is_empty() {
                            println!("(no active scene)");
                        } else {
                            for s in sessions.iter() {
                                println!("  {}", s.display());
                            }
                        }
                    }
                    other => cmd_err!("unknown scene action: {}", other),
                }
            }
        }
        "session" => {
            if parts.len() < 2 {
                cmd_err!("usage: session <save|overwrite|load> ...");
            } else {
                match parts[1].as_str() {
                    "save" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: session save <name>");
                        } else if let Err(e) = validate_session_name(Path::new(&parts[2])) {
                            cmd_err!("{}", e);
                        } else {
                            let dir_or_zip = resolve_against_working_dir(Path::new(&parts[2]));
                            if let Err(e) = save_session(&dir_or_zip, false) {
                                cmd_err!("error: {}", e);
                            }
                        }
                    }
                    "overwrite" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: session overwrite <name>");
                        } else if let Err(e) = validate_session_name(Path::new(&parts[2])) {
                            cmd_err!("{}", e);
                        } else {
                            let dir_or_zip = resolve_against_working_dir(Path::new(&parts[2]));
                            if let Err(e) = save_session(&dir_or_zip, true) {
                                cmd_err!("error: {}", e);
                            }
                        }
                    }
                    "load" => {
                        if parts.len() < 3 {
                            cmd_err!("usage: session load <name>");
                        } else if let Err(e) = validate_session_name(Path::new(&parts[2])) {
                            cmd_err!("{}", e);
                        } else {
                            let name = PathBuf::from(&parts[2]);
                            match load_session(&name) {
                                Ok(script_path) => {
                                    if SCENE_MODE.load(std::sync::atomic::Ordering::Relaxed) {
                                        let canon = std::fs::canonicalize(&script_path).unwrap_or_else(|_| script_path.clone());
                                        let allowed = SCENE_SESSIONS
                                            .lock()
                                            .unwrap()
                                            .iter()
                                            .any(|s| s == &canon);
                                        if !allowed {
                                            cmd_err!("session is not part of active scene");
                                        } else if let Err(msg) =
                                            run_script(&script_path, &spaph_config::ParamValues::new())
                                        {
                                            cmd_err!("session load {}: {}", parts[2], msg);
                                        }
                                    } else if let Err(msg) =
                                        run_script(&script_path, &spaph_config::ParamValues::new())
                                    {
                                        cmd_err!("session load {}: {}", parts[2], msg);
                                    }
                                }
                                Err(e) => cmd_err!("error: {}", e),
                            }
                        }
                    }
                    other => cmd_err!("unknown session action: {}", other),
                }
            }
        }
        "backing" => backing_command(&parts),
        "quit" | "exit" => {
            return false;
        }
        other => cmd_err!("unknown command: {}", other),
    }
    true
}

/// `backing` commands: play a stereo file from `backing_dir` alongside the plugins.
///
/// `backing load <name>`, `play`, `pause`, `stop`, `begin`, `unload`, `seek <seconds>`,
/// `gain <dB>` (absolute), and `backing` alone for status.
fn backing_command(parts: &[String]) {
    use spaph_types::SpaphError;
    let name = || parts[2..].join(" ");
    let result: spaph_types::Result<()> = match parts.get(1).map(String::as_str) {
        None => {
            let st = spaph_backing::status();
            println!(
                "backing: {} | {:?} | {:.1} s | {:+.1} dB",
                st.file.as_deref().unwrap_or("(none)"),
                st.state,
                st.position_secs,
                st.volume_db
            );
            Ok(())
        }
        Some("load") if parts.len() >= 3 => spaph_backing::load(&name()),
        Some("unload") => {
            spaph_backing::unload();
            Ok(())
        }
        Some("play") => spaph_backing::play(),
        Some("pause") => {
            spaph_backing::pause();
            Ok(())
        }
        Some("stop") => spaph_backing::stop(),
        Some("begin") => spaph_backing::begin(),
        Some("seek") if parts.len() == 3 => match parts[2].parse::<f64>() {
            Ok(secs) => spaph_backing::seek_relative(secs),
            Err(_) => Err(SpaphError::Audio(format!("seek: not a number: {}", parts[2]))),
        },
        Some("gain") if parts.len() == 3 => match parts[2].parse::<f32>() {
            Ok(db) => {
                spaph_backing::set_volume_db(db);
                Ok(())
            }
            Err(_) => Err(SpaphError::Audio(format!("gain: not a number: {}", parts[2]))),
        },
        _ => Err(SpaphError::Audio(
            "usage: backing [load <name> | play | pause | stop | begin | unload | seek <s> | gain <dB>]".into(),
        )),
    };
    if let Err(e) = result {
        cmd_err!("backing: {}", e);
    }
}

/// Block until the main thread acknowledges the last command. Returns `false` if the
/// session is ending (ack channel closed or stop requested), so the caller should exit.
fn wait_for_ack(
    ack_rx: &std::sync::mpsc::Receiver<()>,
    stop: &std::sync::atomic::AtomicBool,
) -> bool {
    loop {
        match ack_rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(()) => return true,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    return false;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
        }
    }
}

/// A command waiting for the console thread: typed at the prompt, or received over OSC.
struct ConsoleMsg {
    text: String,
    from_osc: bool,
}

/// A closure queued for the console thread, used by the web server.
#[cfg(feature = "web")]
type ConsoleJob = Box<dyn FnOnce() + Send + 'static>;

#[cfg(feature = "web")]
struct ConsoleJobs {
    tx: std::sync::mpsc::Sender<ConsoleJob>,
    rx: Mutex<Option<std::sync::mpsc::Receiver<ConsoleJob>>>,
}

#[cfg(feature = "web")]
fn console_jobs() -> &'static ConsoleJobs {
    static JOBS: std::sync::OnceLock<ConsoleJobs> = std::sync::OnceLock::new();
    JOBS.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        ConsoleJobs {
            tx,
            rx: Mutex::new(Some(rx)),
        }
    })
}

/// Run `f` on the console thread and wait for its result.
///
/// Plugin loading and editor windows are owned by the console thread. Web handlers run on
/// Tokio worker threads, so they must hand these operations back to the console instead of
/// loading an instance themselves: a plugin loaded on another thread can get the wrong GUI
/// thread affinity, leaving its editor blank or freezing it.
#[cfg(feature = "web")]
pub(crate) fn run_on_console_thread<T, F>(f: F) -> std::result::Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    if on_console_thread() {
        return Ok(f());
    }
    let (result_tx, result_rx) = std::sync::mpsc::sync_channel(1);
    console_jobs()
        .tx
        .send(Box::new(move || {
            let _ = result_tx.send(f());
        }))
        .map_err(|_| "console thread is not running".to_string())?;
    result_rx
        .recv()
        .map_err(|_| "console thread stopped before running the command".to_string())
}

/// True if `line` would end the program (`quit` / `exit` as its first word).
fn is_quit_command(line: &str) -> bool {
    matches!(
        split_args(line).first().map(String::as_str),
        Some("quit") | Some("exit")
    )
}

/// Run a command received over OSC. It runs on the console thread like a typed command, but
/// is non-interactive (see `IN_OSC`), and it cannot end the program.
fn run_osc_line(line: &str) {
    if is_quit_command(line) {
        eprintln!("warning: 'quit' is ignored over OSC");
        return;
    }
    IN_OSC.store(true, Ordering::Relaxed);
    let _ = run_line(line);
    IN_OSC.store(false, Ordering::Relaxed);
}

fn run_shell(osc_port: u16) {
    // Start OSC server
    let bind = format!("0.0.0.0:{}", osc_port);
    let stop = osc_stop();
    stop.store(false, std::sync::atomic::Ordering::Relaxed);
    // Console lines and OSC commands both end up on the console thread through this channel:
    // that thread owns the editor windows, so `plugin show/hide/unload` work from OSC too.
    let (msg_tx, msg_rx) = std::sync::mpsc::channel::<ConsoleMsg>();
    // Web requests that need the console thread (plugin load/unload) wait here.
    #[cfg(feature = "web")]
    let job_rx = console_jobs()
        .rx
        .lock()
        .unwrap()
        .take()
        .expect("console job receiver already taken");
    let osc_tx = msg_tx.clone();
    let handle = std::thread::spawn(move || {
        let on_command = move |cmd: String| {
            let _ = osc_tx.send(ConsoleMsg {
                text: cmd,
                from_osc: true,
            });
        };
        if let Err(e) = spaph_osc::run_server(&bind, on_command, stop.clone()) {
            eprintln!("OSC server error: {}", e);
        }
    });
    *osc_thread_slot().lock().unwrap() = Some(handle);
    eprintln!("OSC listening on 0.0.0.0:{}", osc_port);

    // Save terminal state before rustyline changes it, so we can restore on exit.
    save_terminal();

    // Readline in a background thread so the main thread is free for the audio stream.
    // Acknowledgements from the main thread: a new prompt is shown only after the previous
    // command has finished, so command output never interleaves with the prompt.
    let (ack_tx, ack_rx) = std::sync::mpsc::channel::<()>();
    let stdin_stop_flag = stdin_stop();
    stdin_stop_flag.store(false, std::sync::atomic::Ordering::Relaxed);
    let handle = std::thread::spawn(move || {
        let mut rl = match DefaultEditor::new() {
            Ok(e) => e,
            Err(e) => {
                eprintln!("readline init failed: {}", e);
                return;
            }
        };
        loop {
            if stdin_stop_flag.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            match rl.readline("spaph> ") {
                Ok(line) => {
                    let _ = rl.add_history_entry(line.as_str());
                    let msg = ConsoleMsg {
                        text: line.trim().to_string(),
                        from_osc: false,
                    };
                    if msg_tx.send(msg).is_err() {
                        break;
                    }
                }
                Err(ReadlineError::Interrupted) | Err(ReadlineError::Eof) => {
                    let _ = msg_tx.send(ConsoleMsg {
                        text: "quit".to_string(),
                        from_osc: false,
                    });
                    break;
                }
                Err(e) => {
                    if !stdin_stop().load(std::sync::atomic::Ordering::Relaxed) {
                        eprintln!("readline error: {}", e);
                    }
                    // The OSC thread also holds a sender, so end the console loop explicitly.
                    let _ = msg_tx.send(ConsoleMsg {
                        text: "quit".to_string(),
                        from_osc: false,
                    });
                    break;
                }
            }
            // Wait for the command to finish before prompting again.
            if !wait_for_ack(&ack_rx, &stdin_stop_flag) {
                break;
            }
        }
        // Dropping rl here restores the terminal (rustyline's Drop).
    });
    *stdin_thread_slot().lock().unwrap() = Some(handle);

    // Wait for commands, but wake up regularly to service open editor windows. The prompt
    // itself runs on its own thread, so this loop never blocks the console.
    loop {
        // Run web requests before waiting for the next console line, so a prompt sitting
        // idle does not delay them.
        #[cfg(feature = "web")]
        while let Ok(job) = job_rx.try_recv() {
            job();
        }
        match msg_rx.recv_timeout(EDITOR_FRAME) {
            Ok(msg) if msg.from_osc => run_osc_line(&msg.text),
            Ok(msg) => {
                if !run_line(&msg.text) {
                    break;
                }
                let _ = ack_tx.send(());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        #[cfg(feature = "web")]
        while let Ok(job) = job_rx.try_recv() {
            job();
        }
        pump_editors();
    }
    // Close editor windows on this thread, which created them.
    close_all_editor_windows();
    // Disconnecting the ack channel wakes the reader thread so it exits without needing input.
    drop(ack_tx);
    // Signal the stdin thread to stop and wait briefly for it to restore the terminal.
    stdin_stop().store(true, std::sync::atomic::Ordering::Relaxed);
    restore_terminal();
    // Teardown (including the audio stream) runs in shutdown(), under its timeout.
}

static MANAGER: std::sync::OnceLock<std::sync::Mutex<PluginManager>> = std::sync::OnceLock::new();

pub(crate) fn manager() -> &'static std::sync::Mutex<PluginManager> {
    MANAGER.get_or_init(|| std::sync::Mutex::new(PluginManager::new()))
}

/// Load the configuration: `--config` if given (must exist), else `config/spaph.json`
/// next to the executable or in the working directory if present.
fn load_startup_config(cli: &Cli) -> (Option<PathBuf>, Config) {
    let path = match &cli.config {
        Some(p) => Some(p.clone()),
        None => spaph_config::find_default_config_any(),
    };
    let cfg = match &path {
        Some(p) => spaph_config::load_config(p).unwrap_or_else(|e| {
            eprintln!("error: {}", e);
            std::process::exit(1);
        }),
        None => Config::default(),
    };
    (path, cfg)
}

/// Describe how a child process ended, including Windows exception codes.
fn describe_exit(status: &std::process::ExitStatus) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            let name = match sig {
                4 => "SIGILL",
                6 => "SIGABRT",
                7 => "SIGBUS",
                8 => "SIGFPE",
                11 => "SIGSEGV",
                _ => "signal",
            };
            return format!("{} ({})", name, sig);
        }
    }
    match status.code() {
        Some(code) => format!("exit code {} (0x{:08X})", code, code as u32),
        None => "terminated by an unknown mechanism".to_string(),
    }
}

// winapi 0.3 does not bind OleInitialize in the features we enable.
#[cfg(windows)]
#[link(name = "ole32")]
unsafe extern "system" {
    fn OleInitialize(pv_reserved: *mut std::ffi::c_void) -> i32;
}

/// Initialise a single-threaded COM apartment on the current thread (Windows only).
#[cfg(windows)]
fn init_com_apartment() -> bool {
    let hr = unsafe { OleInitialize(std::ptr::null_mut()) };
    // S_OK (0) and S_FALSE (1) both succeed; S_FALSE means COM was already initialised.
    if hr >= 0 {
        true
    } else {
        eprintln!("probe: OleInitialize failed: HRESULT {:#010X}", hr as u32);
        false
    }
}

#[cfg(not(windows))]
fn init_com_apartment() -> bool {
    false
}

/// Load a plugin in a child process and report how that process ended.
///
/// A crashing plugin takes only the child down, so the parent can print the last step the
/// child reached and the exit/exception code. This is the supported way to find out why a
/// plugin makes spaph disappear on Windows, where a crash otherwise looks like a silent exit.
fn run_probe(path: &Path, class_id: Option<&str>, com: bool) -> ! {
    let exe = std::env::current_exe().unwrap_or_else(|e| {
        eprintln!("probe: cannot find own executable: {}", e);
        std::process::exit(2);
    });
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--probe-child")
        .arg("--probe")
        .arg(path)
        .arg("--log-level")
        .arg("debug");
    if let Some(cid) = class_id {
        cmd.arg("--probe-class").arg(cid);
    }
    if com {
        cmd.arg("--probe-com");
    }
    // No stdin: the child only loads the plugin, then exits. Plain text keeps the captured
    // log readable when it is pasted into a bug report.
    cmd.stdin(std::process::Stdio::null());
    cmd.env("NO_COLOR", "1");
    eprintln!("probe: loading {} in a child process", path.display());
    if com {
        eprintln!("probe: COM/OLE apartment enabled in the child");
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("probe: could not start child: {}", e);
            std::process::exit(2);
        }
    };
    eprintln!("probe: child pid {}", child.id());
    let status = match child.wait() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("probe: could not wait for child: {}", e);
            std::process::exit(2);
        }
    };
    eprintln!("probe: child {}", describe_exit(&status));
    if status.success() {
        eprintln!("probe: plugin loaded and unloaded cleanly");
        std::process::exit(0);
    }
    eprintln!("probe: plugin failed; the last log line above shows the step it reached");
    std::process::exit(1);
}

/// Child side of `--probe`: load one plugin, print its info, unload it, then exit.
fn run_probe_child(path: &Path, class_id: Option<&str>, com: bool) -> ! {
    use spaph_plugin::PluginFactory;

    if com {
        let ok = init_com_apartment();
        tracing::info!(
            "probe: COM/OLE apartment {}",
            if ok { "initialised" } else { "not initialised" }
        );
    }
    tracing::info!("probe: loading {}", path.display());
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_vst3 = path.is_dir() || ext == "vst3";
    tracing::info!("probe: format {}", if is_vst3 { "VST3" } else { "VST2" });
    let loaded = if is_vst3 {
        spaph_vst3::Vst3Factory.load_with_class(path, class_id)
    } else {
        spaph_vst2::Vst2Factory.load(path)
    };
    let mut instance = match loaded {
        Ok(i) => i,
        Err(e) => {
            eprintln!("probe: load failed: {}", e);
            std::process::exit(3);
        }
    };
    let (num_inputs, num_outputs) = {
        let info = instance.info();
        println!("probe: loaded '{}' by {}", info.name, info.vendor);
        println!(
            "probe:   {} inputs, {} outputs, {} parameters",
            info.num_inputs,
            info.num_outputs,
            info.params.len()
        );
        (info.num_inputs as usize, info.num_outputs as usize)
    };

    // Exercise the same lifecycle the audio engine uses. A plugin can load fine and still
    // crash when it is configured, activated or handed its first buffer.
    tracing::info!("probe: setting 48000 Hz, 512 frames");
    instance.set_sample_rate(48000.0);
    instance.set_block_size(512);
    tracing::info!("probe: activating");
    if let Err(e) = instance.activate() {
        eprintln!("probe: activate failed: {}", e);
        std::process::exit(4);
    }
    // Always exercise the audio path. A plugin that advertises no outputs used to skip this,
    // which hid the crash the normal host hit when it handed the plugin zero channel buffers.
    let process_outputs = if num_outputs == 0 {
        tracing::warn!(
            "probe: plugin advertised no audio outputs; forcing stereo to exercise processing"
        );
        2
    } else {
        num_outputs
    };
    tracing::info!("probe: processing one silent block");
    let frames = 512;
    let inputs_storage: Vec<Vec<f32>> = (0..num_inputs).map(|_| vec![0.0; frames]).collect();
    let mut outputs_storage: Vec<Vec<f32>> =
        (0..process_outputs).map(|_| vec![0.0; frames]).collect();
    let inputs: Vec<&[f32]> = inputs_storage.iter().map(|c| c.as_slice()).collect();
    let mut outputs: Vec<&mut [f32]> = outputs_storage
        .iter_mut()
        .map(|c| c.as_mut_slice())
        .collect();
    instance.process(&inputs, &mut outputs, frames);
    tracing::info!("probe: deactivating");
    instance.deactivate();

    tracing::info!("probe: lifecycle complete; unloading");
    drop(instance);
    tracing::info!("probe: unload complete");
    std::process::exit(0);
}

fn init_logging(level: &str) {
    let filter_str = if level == "none" {
        "off".to_string()
    } else {
        // `vst3-host` logs every load step at debug level. Do not hide those when the user
        // asked for debug/trace output, or a crash while loading looks silent.
        let vst3 = match level {
            "trace" => "trace",
            "debug" => "debug",
            _ => "error",
        };
        format!("{},pulseaudio=off,vst3_host={},rustyline=off", level, vst3)
    };
    let filter = tracing_subscriber::EnvFilter::try_new(&filter_str)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("off"));
    // stderr is unbuffered, so the lines printed before a plugin crashes are not lost.
    use std::io::IsTerminal;
    let ansi = std::env::var_os("NO_COLOR").is_none() && std::io::stderr().is_terminal();
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(ansi)
        .init();
}

/// Run a script line by line. Stops at the first failing command (returns its location),
/// and `quit` ends the script without ending the program.
fn run_script(path: &Path, params: &spaph_config::ParamValues) -> std::result::Result<(), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read script {}: {}", path.display(), e))?;
    // Parameters are checked and substituted before the first command runs.
    let lines = spaph_config::bind_script(&text, params)
        .map_err(|e| format!("script {}: {}", path.display(), e))?;
    let was_in_script = IN_SCRIPT.swap(true, Ordering::Relaxed);
    let pushed = path.parent().is_some();
    push_script_dir(path.parent().map(Path::to_path_buf));
    let mut result = Ok(());
    for ScriptLine { line, command } in lines {
        CMD_ERROR.store(false, Ordering::Relaxed);
        let keep_going = run_line(&command);
        if CMD_ERROR.load(Ordering::Relaxed) {
            result = Err(format!(
                "script {}, line {}: '{}' failed; stopping",
                path.display(),
                line,
                command
            ));
            break;
        }
        if !keep_going {
            break;
        }
    }
    // Restore rather than clear: a nested `load` runs inside an outer script.
    IN_SCRIPT.store(was_in_script, Ordering::Relaxed);
    pop_script_dir(pushed);
    result
}

/// Last-chance handler for crashes (e.g. a plugin dereferencing a bad pointer). Without it
/// Windows ends the process silently; this prints the exception code and address first.
#[cfg(windows)]
unsafe extern "system" fn report_crash(
    info: *mut winapi::um::winnt::EXCEPTION_POINTERS,
) -> winapi::um::winnt::LONG {
    unsafe {
        use winapi::um::libloaderapi::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            GetModuleFileNameW, GetModuleHandleExW,
        };
        let record = (*info).ExceptionRecord;
        let addr = (*record).ExceptionAddress as usize;
        // Which module (plugin DLL or host) the faulting instruction belongs to, and the offset in it.
        let mut module = std::ptr::null_mut();
        let located = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            addr as *const u16,
            &mut module,
        );
        let (name, offset) = if located != 0 {
            let mut buf = [0u16; 512];
            let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
            (String::from_utf16_lossy(&buf[..n]), addr - module as usize)
        } else {
            ("unknown module".to_string(), 0)
        };
        // For access violations: ExceptionInformation[0] is 0 = read, 1 = write, 8 = DEP;
        // [1] is the address that was accessed. A value near 0 means a null or bad pointer.
        let access = if (*record).NumberParameters >= 2 {
            let kind = match (*record).ExceptionInformation[0] {
                0 => "read",
                1 => "write",
                8 => "execute",
                _ => "?",
            };
            format!(" ({} of 0x{:X})", kind, (*record).ExceptionInformation[1])
        } else {
            String::new()
        };
        eprintln!(
            "spaph: fatal exception 0x{:08X}{} at 0x{:X} in {} + 0x{:X} (the program stops; see the last log lines above)",
            (*record).ExceptionCode,
            access,
            addr,
            name,
            offset
        );
        // EXCEPTION_EXECUTE_HANDLER: terminate after reporting.
        1
    }
}

/// Build number injected at compile time by `build.rs` (from the GitHub workflow).
/// `None` for local builds.
const BUILD_NUMBER: Option<&str> = option_env!("SPAPH_BUILD_NUMBER");

fn main() {
    #[cfg(windows)]
    unsafe {
        winapi::um::errhandlingapi::SetUnhandledExceptionFilter(Some(report_crash));
    }
    let _ = CONSOLE_THREAD.set(std::thread::current().id());
    // Startup banner (also shown for --help).
    match BUILD_NUMBER {
        Some(n) => eprintln!("Simple Portable Audio Plugin Host - Build {}", n),
        None => eprintln!("Simple Portable Audio Plugin Host - Debug build"),
    }
    let cli = Cli::parse();
    // Working directory: --working-dir / config takes precedence over the executable's
    // directory, so relative paths in scripts, sessions and scenes can be anchored to a
    // data folder instead of the binary's location.
    let working_dir = cli
        .working_dir
        .clone()
        .or_else(|| {
            // Config may set working_dir; load a preliminary config to check.
            // (Full config loading happens later; this only reads the raw value.)
            let path = spaph_config::find_default_config_any();
            path.and_then(|p| spaph_config::load_config(&p).ok())
                .and_then(|c| c.working_dir)
        })
        .unwrap_or_else(exe_dir);
    let _ = std::env::set_current_dir(&working_dir);
    let _ = WORKING_DIR.set(working_dir);
    // Diagnostic mode: load one plugin in a child process so a crash cannot take spaph down.
    // Runs before the config/audio/OSC setup, so nothing else can interfere.
    if let Some(path) = cli.probe.as_deref() {
        let level = cli.log_level.map(|l| l.name()).unwrap_or("debug");
        init_logging(level);
        if cli.probe_child {
            run_probe_child(path, cli.probe_class.as_deref(), cli.probe_com);
        } else {
            run_probe(path, cli.probe_class.as_deref(), cli.probe_com);
        }
    }
    let (config_path, mut cfg) = load_startup_config(&cli);
    let config_dir_path = config_path
        .as_deref()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or_else(default_config_dir);
    let _ = CONFIG_FILE.set(config_path.clone());
    let _ = CONFIG_DIR.set(Some(config_dir_path.clone()));
    let _ = CONFIG.set(std::sync::RwLock::new(cfg.clone()));

    let overrides = Overrides {
        sample_rate: cli.sample_rate,
        buffer_size: cli.buffer_size,
        device_index: cli.audio_device,
        backend: cli.audio_backend.clone(),
        log_level: cli.log_level.map(|l| l.name().to_string()),
        osc_port: cli.osc_port,
        midi_virtual_count: cli.midi_virtual_count,
        working_dir: cli.working_dir.clone(),
        script: cli.script.clone(),
    };
    if let Err(e) = spaph_config::apply_overrides(&mut cfg, &overrides) {
        eprintln!("error: {}", e);
        std::process::exit(1);
    }

    init_logging(cfg.log_level.as_deref().unwrap_or("none"));
    tracing::debug!("config loaded: {:?}", config_path);
    if let Err(e) = spaph_audio::set_backend(cfg.audio.backend.as_deref()) {
        eprintln!("error: {}", e);
        std::process::exit(1);
    }
    {
        let mut d = audio_defaults().lock().unwrap();
        d.sample_rate = cfg.audio.sample_rate;
        d.buffer_size = cfg.audio.buffer_size;
        d.device_index = cfg.audio.device_index;
    }
    // Virtual MIDI devices are fixed for the process lifetime (count from CLI flag,
    // config file, or the built-in default of 1); bindings are set with `midi device`.
    init_virtual_midi_devices(spaph_config::virtual_midi_count(&cfg));

    let config_dir = Some(config_dir_path.as_path());
    if let Some(rate) = cfg.audio.sample_rate {
        spaph_backing::set_output_rate(rate);
    }
    spaph_backing::set_backing_dir(spaph_config::resolve_backing_dir(&cfg, config_dir));

    let script = spaph_config::resolve_script(&cfg, config_dir);
    if let Some(script) = script {
        if let Err(msg) = run_script(&script, &spaph_config::ParamValues::new()) {
            eprintln!("error: {}", msg);
            shutdown(1);
        }
    }

    // Eagerly create the audio stream so the node is always visible.
    if let Err(e) = spaph_audio::start_stream_with(
        cfg.audio.sample_rate,
        cfg.audio.buffer_size,
        cfg.audio.device_index,
    ) {
        eprintln!("audio stream error: {}", e);
    }
    #[cfg(feature = "web")]
    if cli.web {
        // Accept web requests only once the audio backend and stream are ready. Plugin
        // load/unload is dispatched to the console thread started by `run_shell`.
        web::spawn(cli.web_port);
    }
    run_shell(cfg.osc.port.unwrap_or(9000));
    shutdown(0);
}

#[cfg(test)]
mod tests {
    use super::{
        is_quit_command, is_virtual_midi_device, match_device, midi_channel_of,
        midi_event_passes, midi_matches, parse_midi_channel, parse_note, parse_note_range,
        resolve_midi_device_token, split_args, transpose_midi_event,
    };
    use spaph_core::MidiEventFilter;

    #[test]
    fn quit_detected_as_first_word() {
        assert!(is_quit_command("quit"));
        assert!(is_quit_command("  exit  "));
        assert!(is_quit_command("quit now"));
    }

    #[test]
    fn other_commands_are_not_quit() {
        assert!(!is_quit_command("master 0.5"));
        assert!(!is_quit_command("load quit.spaph"));
        assert!(!is_quit_command(""));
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
    fn midi_channel_of_note_on() {
        assert_eq!(midi_channel_of(&[0x90, 60, 100]), Some(1));
        assert_eq!(midi_channel_of(&[0x9F, 60, 100]), Some(16));
    }

    #[test]
    fn midi_channel_of_cc() {
        assert_eq!(midi_channel_of(&[0xB3, 7, 100]), Some(4));
    }

    #[test]
    fn midi_channel_of_system_is_none() {
        assert_eq!(midi_channel_of(&[0xF8]), None);
        assert_eq!(midi_channel_of(&[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7]), None);
        assert_eq!(midi_channel_of(&[]), None);
    }

    #[test]
    fn midi_event_passes_range() {
        let range = Some((55u8, 67u8));
        // G3 (55) passes
        assert!(midi_event_passes(
            &[0x90, 55, 100],
            range,
            MidiEventFilter::All
        ));
        // G#4 (68) filtered
        assert!(!midi_event_passes(
            &[0x90, 68, 100],
            range,
            MidiEventFilter::All
        ));
        // G4 (67) passes
        assert!(midi_event_passes(
            &[0x90, 67, 100],
            range,
            MidiEventFilter::All
        ));
    }

    #[test]
    fn note_parsing_roundtrip() {
        assert_eq!(parse_note("C4"), Some(60));
        assert_eq!(parse_note("G3"), Some(55));
        assert_eq!(parse_note("G#3"), Some(56));
        assert_eq!(parse_note("G4"), Some(67));
        assert_eq!(parse_note("G#4"), Some(68));
        assert_eq!(parse_note_range("G3-G4"), Some((55, 67)));
        assert_eq!(parse_note_range("G3"), Some((55, 55)));
    }

    #[test]
    fn midi_matches_no_filter_matches_all() {
        assert!(midi_matches(&[0x90, 60, 100], None));
        assert!(midi_matches(&[0x80, 60, 0], None));
        assert!(midi_matches(&[0xF8], None));
    }

    #[test]
    fn midi_matches_filter_accepts_matching_channel() {
        assert!(midi_matches(&[0x90, 60, 100], Some(1)));
        assert!(midi_matches(&[0xB0, 7, 100], Some(1)));
    }

    #[test]
    fn midi_matches_filter_rejects_other_channel() {
        assert!(!midi_matches(&[0x91, 60, 100], Some(1)));
        assert!(!midi_matches(&[0x9F, 60, 100], Some(1)));
    }

    #[test]
    fn transpose_midi_event_transposes_notes() {
        assert_eq!(transpose_midi_event(&[0x90, 60, 100], 2), vec![0x90, 62, 100]);
        assert_eq!(transpose_midi_event(&[0x80, 60, 0], -2), vec![0x80, 58, 0]);
        assert_eq!(transpose_midi_event(&[0xA0, 60, 50], 12), vec![0xA0, 72, 50]);
        assert_eq!(transpose_midi_event(&[0xB0, 7, 100], 5), vec![0xB0, 7, 100]);
        assert_eq!(transpose_midi_event(&[0x90, 127, 100], 2), vec![0x90, 127, 100]);
        assert_eq!(transpose_midi_event(&[0x90, 0, 100], -2), vec![0x90, 0, 100]);
        assert_eq!(transpose_midi_event(&[], 3), Vec::<u8>::new());
    }

    #[test]
    fn midi_matches_filter_passes_system_messages() {
        assert!(midi_matches(&[0xF8], Some(1)));
        assert!(midi_matches(&[0xF0, 0x00], Some(1)));
    }

    #[test]
    fn parse_midi_channel_valid() {
        for c in 1u8..=16 {
            assert_eq!(parse_midi_channel(&c.to_string()).unwrap(), c);
        }
    }

    #[test]
    fn parse_midi_channel_invalid() {
        assert!(parse_midi_channel("0").is_err());
        assert!(parse_midi_channel("17").is_err());
        assert!(parse_midi_channel("abc").is_err());
        assert!(parse_midi_channel("").is_err());
    }

    #[test]
    fn match_device_by_index_needs_no_name() {
        assert_eq!(match_device("1", &[]).unwrap(), 1);
    }

    #[test]
    fn match_device_by_partial_name_ignores_case() {
        let names = vec![
            "Speakers (Realtek)".to_string(),
            "Haut-parleurs (Scarlett Solo USB)".to_string(),
        ];
        assert_eq!(match_device("scarlett solo", &names).unwrap(), 1);
    }

    #[test]
    fn match_device_unknown_name_is_an_error() {
        let names = vec!["Speakers (Realtek)".to_string()];
        assert!(
            match_device("Scarlett", &names)
                .unwrap_err()
                .contains("no audio device matches")
        );
    }

    #[test]
    fn virtual_midi_device_names_within_count() {
        assert!(is_virtual_midi_device("midi1", 3));
        assert!(is_virtual_midi_device("midi2", 3));
        assert!(is_virtual_midi_device("midi3", 3));
        assert!(is_virtual_midi_device("midi1", 1));
    }

    #[test]
    fn virtual_midi_device_names_outside_count() {
        assert!(!is_virtual_midi_device("midi4", 3));
        assert!(!is_virtual_midi_device("midi2", 1));
        assert!(!is_virtual_midi_device("midi1", 0));
    }

    #[test]
    fn virtual_midi_device_names_are_strict() {
        assert!(!is_virtual_midi_device("midi0", 3));
        assert!(!is_virtual_midi_device("midi01", 3));
        assert!(!is_virtual_midi_device("MIDI1", 3));
        assert!(!is_virtual_midi_device("midi", 3));
        assert!(!is_virtual_midi_device("midi1x", 3));
        assert!(!is_virtual_midi_device("1", 3));
        assert!(!is_virtual_midi_device("", 3));
    }

    #[test]
    fn resolve_midi_device_by_index_and_exact_name() {
        let names = vec![
            "Minilab 3".to_string(),
            "KeyLab 61".to_string(),
            "Midi Through:Midi Through Port-0 14:0".to_string(),
        ];
        assert_eq!(resolve_midi_device_token("1", &names).unwrap(), "KeyLab 61");
        assert_eq!(
            resolve_midi_device_token("Minilab 3", &names).unwrap(),
            "Minilab 3"
        );
    }

    #[test]
    fn resolve_midi_device_by_unique_partial_name() {
        let names = vec!["Minilab 3".to_string(), "KeyLab 61".to_string()];
        assert_eq!(
            resolve_midi_device_token("minilab", &names).unwrap(),
            "Minilab 3"
        );
    }

    #[test]
    fn resolve_midi_device_ambiguous_and_unknown_are_errors() {
        let names = vec!["USB MIDI A".to_string(), "USB MIDI B".to_string()];
        let err = resolve_midi_device_token("usb", &names).unwrap_err();
        assert!(err.contains("more than one port"), "{err}");
        let err = resolve_midi_device_token("Nope", &names).unwrap_err();
        assert!(err.contains("no midi input port matches"), "{err}");
        let err = resolve_midi_device_token("9", &names).unwrap_err();
        assert!(err.contains("no midi input port at index 9"), "{err}");
    }

    #[test]
    fn match_device_ambiguous_name_lists_candidates() {
        let names = vec!["USB Audio A".to_string(), "USB Audio B".to_string()];
        let err = match_device("usb", &names).unwrap_err();
        assert!(err.contains("more than one device"), "{err}");
        assert!(
            err.contains("[0] USB Audio A") && err.contains("[1] USB Audio B"),
            "{err}"
        );
    }

    #[test]
    fn script_option_parses() {
        use clap::Parser;
        let cli = super::Cli::try_parse_from(["spaph", "--script", "/tmp/gig.spaph"]).unwrap();
        assert_eq!(
            cli.script.as_deref(),
            Some(std::path::Path::new("/tmp/gig.spaph"))
        );
    }

    #[test]
    fn probe_options_parse() {
        use clap::Parser;
        let cli = super::Cli::try_parse_from([
            "spaph",
            "--probe",
            "/tmp/plugin.vst3",
            "--probe-class",
            "ABCD",
            "--probe-com",
        ])
        .unwrap();
        assert_eq!(
            cli.probe.as_deref(),
            Some(std::path::Path::new("/tmp/plugin.vst3"))
        );
        assert_eq!(cli.probe_class.as_deref(), Some("ABCD"));
        assert!(cli.probe_com);
        assert!(!cli.probe_child);
    }

    #[cfg(unix)]
    #[test]
    fn describe_exit_names_a_crash_signal() {
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg("kill -SEGV $$")
            .status()
            .unwrap();
        assert!(super::describe_exit(&status).contains("SIGSEGV"));
    }
}
