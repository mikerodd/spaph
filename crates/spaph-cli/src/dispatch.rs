//! Command dispatch from prompt lines, OSC, and scripts.

use crate::*;

/// Maximum `load` nesting depth; deeper loads are refused with an error.
pub(crate) const MAX_LOAD_DEPTH: u32 = 8;

pub(crate) use spaph_config::split_args;

/// A top-level console command handler.
pub(crate) type CommandHandler = fn(&[String]) -> CommandResult;

/// Top-level commands. `quit`/`exit` are handled by `run_line` because they end the loop.
pub(crate) const COMMANDS: &[(&str, CommandHandler)] = &[
    ("help", run_help),
    ("plugin", run_plugin),
    ("midi", run_midi),
    ("audio", run_audio),
    ("disconnect", run_disconnect),
    ("backend", run_backend),
    ("exec", run_exec),
    ("scene", run_scene),
    ("session", run_session),
    ("backing", backing_command),
    ("transport", run_transport),
];

/// The handler for a top-level command, if it is one.
pub fn command_handler(name: &str) -> Option<CommandHandler> {
    COMMANDS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, handler)| *handler)
}

pub(crate) fn run_line(line: &str) -> bool {
    let parts = split_args(line);
    if parts.is_empty() {
        return true;
    }
    match parts[0].as_str() {
        "quit" | "exit" => return false,
        other => match command_handler(other) {
            Some(handler) => report_command(handler(&parts)),
            None => report_command(Err(CommandError::failed(format!(
                "unknown command: {}",
                other
            )))),
        },
    }
    true
}

/// `exec <script> [param=value ...]`
pub(crate) fn run_exec(parts: &[String]) -> CommandResult {
    if parts.len() < 2 {
        return Err(CommandError::failed("usage: exec <script>".to_string()));
    }
    if state::execution().load_depth() >= MAX_LOAD_DEPTH {
        return Err(CommandError::failed(format!(
            "exec: scripts nested too deep (max {})",
            MAX_LOAD_DEPTH
        )));
    }
    let params = spaph_config::parse_param_args(&parts[2..])
        .map_err(|e| CommandError::failed(format!("exec {}: {}", parts[1], e)))?;
    // exec only works with an explicit script filename (no session/directory resolution).
    let script_path = if Path::new(&parts[1]).is_absolute() {
        PathBuf::from(&parts[1])
    } else {
        // Inside a script, an existing script-relative candidate wins; otherwise
        // keep the path relative and let resolve_script anchor it to the
        // working dir, like every other operation path.
        match current_script_dir()
            .map(|sd| sd.join(&parts[1]))
            .filter(|c| c.exists())
        {
            Some(cand) => cand,
            None => PathBuf::from(&parts[1]),
        }
    };
    let cfg = spaph_config::Config {
        script: Some(script_path),
        ..Default::default()
    };
    let wd = working_dir();
    let Some(path) = spaph_config::resolve_script(&cfg, Some(&wd)) else {
        return Err(CommandError::failed("usage: exec <script>".to_string()));
    };
    state::execution().enter_load();
    let result = run_script(&path, &params);
    state::execution().leave_load();
    // A failing line in the executed script is an error of this command too,
    // so the calling script stops as well.
    result.map_err(|msg| CommandError::failed(format!("exec {}: {}", parts[1], msg)))?;
    Ok(Vec::new().to_output())
}

/// `backend list`
pub(crate) fn run_backend(parts: &[String]) -> CommandResult {
    if parts.len() >= 2 && parts[1] == "list" {
        Ok(spaph_audio::backend_list()
            .into_iter()
            .map(|(name, avail, current)| {
                let mark = if current { " (current)" } else { "" };
                let status = if avail { "available" } else { "unavailable" };
                format!("  {}  {}{}", name, status, mark)
            })
            .collect::<Vec<_>>()
            .to_output())
    } else {
        Err(CommandError::failed("usage: backend list".to_string()))
    }
}

/// `help [all|plugin|midi|audio|backing|session|disconnect|exec]`
pub(crate) fn run_help(parts: &[String]) -> CommandResult {
    let topic = parts.get(1).map(String::as_str);
    match topic {
        None => Ok(help::print_help().to_output()),
        Some(name) => {
            let name = if name == "plugins" { "plugin" } else { name };
            match help::render_topic(name) {
                Some(lines) => Ok(lines.to_output()),
                None => Err(CommandError::failed(format!(
                    "unknown help topic: {} (try: {})",
                    name,
                    crate::grammar::topic_names()
                ))),
            }
        }
    }
}

/// `disconnect [all|audio|midi]`
pub(crate) fn run_disconnect(parts: &[String]) -> CommandResult {
    if parts.len() == 1 {
        disconnect_all_audio();
        disconnect_all_midi();
        return Ok(vec!["disconnected".to_string()].to_output());
    }
    match parts[1].as_str() {
        "all" => {
            disconnect_all_audio();
            disconnect_all_midi();
            Ok(vec!["disconnected".to_string()].to_output())
        }
        "audio" => {
            disconnect_all_audio();
            Ok(vec!["audio disconnected".to_string()].to_output())
        }
        "midi" => {
            disconnect_all_midi();
            Ok(vec!["midi disconnected".to_string()].to_output())
        }
        other => Err(CommandError::failed(format!(
            "usage: disconnect <all|audio|midi> (got '{}')",
            other
        ))),
    }
}
