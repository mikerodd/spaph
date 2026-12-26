//! CLI bootstrap, configuration loading, probing, logging, and script startup.

use crate::*;

#[derive(Copy, Clone, Debug, ValueEnum)]
pub(crate) enum LogLevel {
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
pub(crate) struct Cli {
    /// Configuration file (default: <exe>/config/spaph.json, then ./config/spaph.json)
    #[arg(long)]
    pub(crate) config: Option<PathBuf>,

    /// Script file to run at startup (overrides `script` in the config file)
    #[arg(long, value_name = "FILE")]
    pub(crate) script: Option<PathBuf>,

    /// Sample rate override (Hz)
    #[arg(long)]
    pub(crate) sample_rate: Option<u32>,

    /// Buffer size override (frames)
    #[arg(long)]
    pub(crate) buffer_size: Option<u32>,

    /// Audio output device index override
    #[arg(long)]
    pub(crate) audio_device: Option<usize>,

    /// Audio backend override (e.g. wasapi, asio, alsa, jack)
    #[arg(long)]
    pub(crate) audio_backend: Option<String>,

    /// Log level override
    #[arg(long, value_enum)]
    pub(crate) log_level: Option<LogLevel>,

    /// OSC port override
    #[arg(long)]
    pub(crate) osc_port: Option<u16>,

    /// Number of virtual MIDI devices to create at startup (`midi1`..`midiN`, default 1)
    #[arg(long)]
    pub(crate) midi_virtual_count: Option<usize>,

    /// Start embedded web server
    #[arg(long)]
    pub(crate) web: bool,

    /// Web server port
    #[arg(long, default_value = "8080")]
    pub(crate) web_port: u16,

    /// Load a plugin in an isolated child process and report where it fails (diagnostic)
    #[arg(long, value_name = "PLUGIN")]
    pub(crate) probe: Option<PathBuf>,

    /// Audio class id to load with --probe (VST3 bundles with several classes)
    #[arg(long, value_name = "CLASS_ID")]
    pub(crate) probe_class: Option<String>,

    /// Working directory for resolving relative paths (default: executable's directory)
    #[arg(long, value_name = "DIR")]
    pub(crate) working_dir: Option<PathBuf>,

    /// Initialise COM (OLE, single-threaded apartment) in the probe child before loading
    #[arg(long)]
    pub(crate) probe_com: bool,

    /// Internal: child side of --probe
    #[arg(long, hide = true)]
    pub(crate) probe_child: bool,

    /// Interactive preset migration: open each plugin from the jobs file, pick the
    /// preset in its UI, press Enter to save it into the preset library
    #[arg(long, value_name = "FILE")]
    pub(crate) preset_save: Option<PathBuf>,

    /// With --preset-save: copy saved masters into the session slot files (no picking)
    #[arg(long)]
    pub(crate) preset_distribute: bool,

    /// With --preset-save: only list the jobs, without loading any plugin
    #[arg(long)]
    pub(crate) preset_dry_run: bool,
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

pub(crate) use spaph_app::exe_dir;

/// The startup anchor for all relative-path resolution. Falls back to the live CWD
/// (and ultimately `.`) only before the working directory is set during `main()`.
pub(crate) fn working_dir() -> PathBuf {
    state::app()
        .working_dir()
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

pub(crate) fn current_script_dir() -> Option<PathBuf> {
    state::execution().current_script_dir()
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

pub(crate) fn push_script_dir(dir: Option<PathBuf>) -> bool {
    state::execution().push_script_dir(dir)
}

pub(crate) fn pop_script_dir(pushed: bool) {
    state::execution().pop_script_dir(pushed);
}

pub(crate) use state::manager;

/// Load the configuration: `--config` if given (must exist), else `config/spaph.json`
/// next to the executable or in the working directory if present.
pub(crate) fn load_startup_config(cli: &Cli) -> (Option<PathBuf>, Config) {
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
pub(crate) fn describe_exit(status: &std::process::ExitStatus) -> String {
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
pub(crate) fn init_com_apartment() -> bool {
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
pub(crate) fn init_com_apartment() -> bool {
    false
}

/// Load a plugin in a child process and report how that process ended.
///
/// A crashing plugin takes only the child down, so the parent can print the last step the
/// child reached and the exit/exception code. This is the supported way to find out why a
/// plugin makes spaph disappear on Windows, where a crash otherwise looks like a silent exit.
pub(crate) fn run_probe(path: &Path, class_id: Option<&str>, com: bool) -> ! {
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
pub(crate) fn run_probe_child(path: &Path, class_id: Option<&str>, com: bool) -> ! {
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

pub(crate) fn init_logging(level: &str) {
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
pub(crate) fn run_script(
    path: &Path,
    params: &spaph_config::ParamValues,
) -> std::result::Result<(), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read script {}: {}", path.display(), e))?;
    // Parameters are checked and substituted before the first command runs.
    let lines = spaph_config::bind_script(&text, params)
        .map_err(|e| format!("script {}: {}", path.display(), e))?;
    let was_in_script = state::execution().set_in_script(true);
    let pushed = push_script_dir(path.parent().map(Path::to_path_buf));
    let mut result = Ok(());
    for ScriptLine { line, command } in lines {
        state::execution().set_cmd_error(false);
        let keep_going = run_line(&command);
        if state::execution().cmd_error() {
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
    state::execution().set_in_script(was_in_script);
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

/// The startup banner: the release version, and the CI build number when there is one.
fn banner(build: Option<&str>) -> String {
    let version = env!("CARGO_PKG_VERSION");
    match build {
        Some(n) => format!(
            "Simple Portable Audio Plugin Host - v{} - Build {}",
            version, n
        ),
        None => format!(
            "Simple Portable Audio Plugin Host - v{} - Debug build",
            version
        ),
    }
}

pub(crate) fn run_main() {
    #[cfg(windows)]
    unsafe {
        winapi::um::errhandlingapi::SetUnhandledExceptionFilter(Some(report_crash));
    }
    state::runtime().set_console_thread(std::thread::current().id());
    // Startup banner (also shown for --help).
    eprintln!("{}", banner(BUILD_NUMBER));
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
    state::app().set_working_dir(working_dir);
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
    state::app().set_config(config_path.clone(), config_dir_path.clone(), cfg.clone());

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
    // Preset-migration mode: runs on this (console) thread so plugin editors can be
    // opened and pumped here, like the interactive shell. Exits before any script,
    // audio stream or web server starts.
    if let Some(jobs) = cli.preset_save.as_deref() {
        if cli.preset_distribute && cli.preset_dry_run {
            eprintln!("error: --preset-distribute and --preset-dry-run cannot be combined");
            shutdown(2);
        }
        let code =
            crate::preset_save::run_preset_save(jobs, cli.preset_distribute, cli.preset_dry_run);
        shutdown(code);
    }
    if cli.preset_distribute || cli.preset_dry_run {
        eprintln!("error: --preset-distribute/--preset-dry-run require --preset-save <jobs.json>");
        shutdown(2);
    }
    if let Err(e) = spaph_audio::set_backend(cfg.audio.backend.as_deref()) {
        eprintln!("error: {}", e);
        std::process::exit(1);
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
    if let Some(script) = script
        && let Err(msg) = run_script(&script, &spaph_config::ParamValues::new())
    {
        eprintln!("error: {}", msg);
        shutdown(1);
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
        web_host::spawn_web(cli.web_port);
    }
    run_shell(cfg.osc.port.unwrap_or(9000));
    shutdown(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_shows_version_and_build() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(
            banner(Some("103")),
            format!(
                "Simple Portable Audio Plugin Host - v{} - Build 103",
                version
            )
        );
        assert_eq!(
            banner(None),
            format!(
                "Simple Portable Audio Plugin Host - v{} - Debug build",
                version
            )
        );
    }

    #[test]
    fn script_option_parses() {
        use clap::Parser;
        let cli = Cli::try_parse_from(["spaph", "--script", "/tmp/gig.spaph"]).unwrap();
        assert_eq!(
            cli.script.as_deref(),
            Some(std::path::Path::new("/tmp/gig.spaph"))
        );
    }
    #[test]
    fn probe_options_parse() {
        use clap::Parser;
        let cli = Cli::try_parse_from([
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
    #[test]
    fn preset_save_options_parse() {
        use clap::Parser;
        let cli = Cli::try_parse_from(["spaph", "--preset-save", "jobs.json", "--preset-dry-run"])
            .unwrap();
        assert_eq!(
            cli.preset_save.as_deref(),
            Some(std::path::Path::new("jobs.json"))
        );
        assert!(cli.preset_dry_run);
        assert!(!cli.preset_distribute);
        let cli =
            Cli::try_parse_from(["spaph", "--preset-save", "jobs.json", "--preset-distribute"])
                .unwrap();
        assert!(cli.preset_distribute);
        assert!(!cli.preset_dry_run);
    }
    #[cfg(unix)]
    #[test]
    fn describe_exit_names_a_crash_signal() {
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg("kill -SEGV $$")
            .status()
            .unwrap();
        assert!(describe_exit(&status).contains("SIGSEGV"));
    }
}
