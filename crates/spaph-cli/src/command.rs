//! Typed command results and output accumulation.
//!
//! Command handlers return a `CommandResult` instead of printing directly. The dispatcher
//! (`report_command`) is the single place that writes command output and sets the script
//! failure flag.

use crate::state;

/// A command that failed. `output` is printed first (lines produced before the failure),
/// then `message`. An error sets the failure flag that scripts check; a warning does not.
pub(crate) struct CommandError {
    pub(crate) output: Vec<String>,
    pub(crate) message: String,
    pub(crate) warning: bool,
}

impl CommandError {
    pub(crate) fn failed(message: String) -> Self {
        Self {
            output: Vec::new(),
            message,
            warning: false,
        }
    }

    pub(crate) fn warning(message: String) -> Self {
        Self {
            output: Vec::new(),
            message,
            warning: true,
        }
    }

    pub(crate) fn with_output(mut self, output: Vec<String>) -> Self {
        self.output = output;
        self
    }
}

pub(crate) enum CommandOutput {
    Lines(Vec<String>),
    /// Interactive command that reports lines as they happen. The dispatcher runs it on the
    /// calling (console) thread and routes every emitted line through its own output path.
    Live(Box<dyn FnOnce(&mut dyn FnMut(&str)) -> std::result::Result<(), CommandError>>),
}

pub(crate) type CommandResult = std::result::Result<CommandOutput, CommandError>;

/// Lets command handlers convert plain line lists (and helper results carrying them)
/// into `CommandOutput` without repeating the variant at every return site.
pub(crate) trait ToCommandOutput {
    type Out;
    fn to_output(self) -> Self::Out;
}

impl ToCommandOutput for Vec<String> {
    type Out = CommandOutput;
    fn to_output(self) -> CommandOutput {
        CommandOutput::Lines(self)
    }
}

impl ToCommandOutput for std::result::Result<Vec<String>, CommandError> {
    type Out = CommandResult;
    fn to_output(self) -> CommandResult {
        self.map(CommandOutput::Lines)
    }
}

/// Accumulates a helper's stdout lines and stderr diagnostics before turning them
/// into a `CommandResult`. Diagnostics keep their order; any error diagnostic marks
/// the result as failed, while warnings alone leave the script failure flag clear.
#[derive(Default)]
pub(crate) struct OutputBuffer {
    lines: Vec<String>,
    diagnostics: Vec<(String, bool)>,
}

impl OutputBuffer {
    pub(crate) fn line(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    pub(crate) fn warning(&mut self, message: impl Into<String>) {
        self.diagnostics.push((message.into(), false));
    }

    pub(crate) fn error(&mut self, message: impl Into<String>) {
        self.diagnostics.push((message.into(), true));
    }

    pub(crate) fn finish(self) -> CommandResult {
        if self.diagnostics.is_empty() {
            return Ok(CommandOutput::Lines(self.lines));
        }
        let sets_failure = self.diagnostics.iter().any(|(_, failed)| *failed);
        let message = self
            .diagnostics
            .into_iter()
            .map(|(m, _)| m)
            .collect::<Vec<_>>()
            .join("\n");
        let err = if sets_failure {
            CommandError::failed(message)
        } else {
            CommandError::warning(message)
        };
        Err(err.with_output(self.lines))
    }
}

/// A loaded plugin plus the output produced while loading or auto-connecting it.
pub(crate) struct LoadedPlugin {
    pub(crate) output: OutputBuffer,
}

impl LoadedPlugin {
    pub(crate) fn into_command_result(self) -> CommandResult {
        self.output.finish()
    }
}

/// Format an app error the way the command code did: a "not found" message stays raw,
/// every other error gets the `error:` prefix.
pub(crate) fn command_error(e: spaph_types::SpaphError) -> CommandError {
    match e {
        spaph_types::SpaphError::NotFound(message) => CommandError::failed(message),
        other => CommandError::failed(format!("error: {}", other)),
    }
}

/// Print a command's outcome the way `run_line` reports it: output lines, then the error.
pub(crate) fn report_command(result: CommandResult) {
    match result {
        Ok(CommandOutput::Lines(lines)) => lines.iter().for_each(|l| println!("{l}")),
        Ok(CommandOutput::Live(run)) => {
            if let Err(e) = run(&mut |line| println!("{line}")) {
                report_error(e);
            }
        }
        Err(e) => report_error(e),
    }
}

pub(crate) fn report_error(e: CommandError) {
    e.output.iter().for_each(|l| println!("{l}"));
    if e.warning {
        eprintln!("{}", e.message);
    } else {
        state::execution().set_cmd_error(true);
        eprintln!("{}", e.message);
    }
}

