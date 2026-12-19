//! Command dispatch from prompt lines, OSC, and scripts.

use crate::*;

/// Maximum `load` nesting depth; deeper loads are refused with an error.
pub(crate) const MAX_LOAD_DEPTH: u32 = 8;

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

pub(crate) fn run_line(line: &str) -> bool {
    let parts = split_args(line);
    if parts.is_empty() {
        return true;
    }
    match parts[0].as_str() {
        "help" => report_command(run_help(&parts)),
        "plugin" => report_command(run_plugin(&parts)),
        "midi" => report_command(run_midi(&parts)),
        "audio" => report_command(run_audio(&parts)),
        "disconnect" => report_command(run_disconnect(&parts)),
        "backend" => report_command(run_backend(&parts)),
        "exec" => report_command(run_exec(&parts)),
        "scene" => report_command(run_scene(&parts)),
        "session" => report_command(run_session(&parts)),
        "backing" => report_command(backing_command(&parts)),
        "quit" | "exit" => {
            return false;
        }
        other => report_command(Err(CommandError::failed(format!(
            "unknown command: {}",
            other
        )))),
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
    let base = state::app().config_dir();
    let base = base.as_deref();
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
    let Some(path) = spaph_config::resolve_script(&cfg, base) else {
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
        Some("all") => Ok(help::print_help_all().to_output()),
        Some("plugin" | "plugins") => Ok(help::print_help_plugin().to_output()),
        Some("midi") => Ok(help::print_help_midi().to_output()),
        Some("audio") => Ok(help::print_help_audio().to_output()),
        Some("backing") => Ok(help::print_help_backing().to_output()),
        Some("session") => Ok(help::print_help_session().to_output()),
        Some("disconnect") => Ok(help::print_help_disconnect().to_output()),
        Some("exec") => Ok(help::print_help_exec().to_output()),
        Some(other) => Err(CommandError::failed(format!(
            "unknown help topic: {} (try: plugin, midi, audio, backing, session, disconnect, exec, all)",
            other
        ))),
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
