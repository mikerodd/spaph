//! Console command grammar: every command line shown by help, plus the topic layout.
//!
//! This table is the single source for help output. Tests check it against the command
//! dispatchers, so a command cannot exist in one without the other.

/// One command (or command summary) line in the help grammar.
pub(crate) struct HelpLine {
    /// The command usage, for example `plugin load <path> [as <name>]`.
    pub(crate) usage: &'static str,
    /// What the command does.
    pub(crate) summary: &'static str,
    /// Column where the summary starts, after the two-space indent.
    pub(crate) column: usize,
}

/// A help topic: its header lines and the [`LINES`] entries it shows, in order.
pub(crate) struct HelpTopic {
    pub(crate) name: &'static str,
    pub(crate) header: &'static [&'static str],
    pub(crate) lines: &'static [usize],
}

/// Every distinct help line, shared between topics.
pub(crate) const LINES: &[HelpLine] = &[
    HelpLine {
        usage: "help",
        summary: "Show this help",
        column: 30,
    },
    HelpLine {
        usage: "plugin load <path>[,<class>] [as <name>] [auto]",
        summary: "Load a plugin; optional class, alias, auto-connect",
        column: 49,
    },
    HelpLine {
        usage: "plugin fav add <name-or-path>",
        summary: "Add a plugin to favorites",
        column: 32,
    },
    HelpLine {
        usage: "plugin fav remove <name-or-path>",
        summary: "Remove a plugin from favorites",
        column: 33,
    },
    HelpLine {
        usage: "plugin scan",
        summary: "Scan plugin_dirs and build plugin-index.json",
        column: 31,
    },
    HelpLine {
        usage: "plugin classes <path>",
        summary: "List the plugin classes contained in a VST3 bundle",
        column: 31,
    },
    HelpLine {
        usage: "plugin list",
        summary: "List loaded plugins",
        column: 30,
    },
    HelpLine {
        usage: "plugin list avail [pattern]",
        summary: "List available plugins from the index",
        column: 31,
    },
    HelpLine {
        usage: "plugin list fav [pattern]",
        summary: "List favorite plugins",
        column: 31,
    },
    HelpLine {
        usage: "plugin unload <id|all>",
        summary: "Unload a plugin by id or alias, or all plugins (also disconnects MIDI and audio)",
        column: 30,
    },
    HelpLine {
        usage: "plugin show <id>",
        summary: "Open plugin editor window (VST2 and VST3); prompt stays usable",
        column: 30,
    },
    HelpLine {
        usage: "plugin hide <id>",
        summary: "Close plugin editor window",
        column: 30,
    },
    HelpLine {
        usage: "plugin connect <src> <dst>",
        summary: "Feed plugin <src>'s output into plugin <dst>'s audio input",
        column: 30,
    },
    HelpLine {
        usage: "plugin disconnect <dst>",
        summary: "Remove the audio input link of plugin <dst>",
        column: 30,
    },
    HelpLine {
        usage: "plugin preset list <id>",
        summary: "List presets of a plugin",
        column: 30,
    },
    HelpLine {
        usage: "plugin preset select <id> <n>",
        summary: "Select a preset (1-based)",
        column: 30,
    },
    HelpLine {
        usage: "plugin preset scan <dir>",
        summary: "Scan a directory for preset files",
        column: 30,
    },
    HelpLine {
        usage: "plugin preset load <id> <file>",
        summary: "Load a preset file into a plugin",
        column: 31,
    },
    HelpLine {
        usage: "plugin preset save <id> <file>",
        summary: "Save current state as preset file",
        column: 31,
    },
    HelpLine {
        usage: "plugin param list <id>",
        summary: "List plugin parameters",
        column: 31,
    },
    HelpLine {
        usage: "plugin param get <id> <idx>",
        summary: "Get a parameter value",
        column: 30,
    },
    HelpLine {
        usage: "plugin param set <id> <idx> <value>",
        summary: "Set a parameter value",
        column: 37,
    },
    HelpLine {
        usage: "plugin gain <id> <level>",
        summary: "Set host-side output gain for a plugin",
        column: 30,
    },
    HelpLine {
        usage: "midi list",
        summary: "List virtual devices and MIDI input ports",
        column: 30,
    },
    HelpLine {
        usage: "midi listen <virtual> [ch]",
        summary: "Capture MIDI input, optional channel filter 1..=16",
        column: 30,
    },
    HelpLine {
        usage: "midi connect <virtual> <id> [only <range>] [ch] [NOCC|CC|ALL] [transpose <offset>]",
        summary: "Connect MIDI",
        column: 84,
    },
    HelpLine {
        usage: "midi device",
        summary: "Show virtual MIDI devices (midi1..midiN) and bindings",
        column: 30,
    },
    HelpLine {
        usage: "midi device <virtual> <name|index>",
        summary: "Bind virtual device to a real MIDI input (rest of line)",
        column: 36,
    },
    HelpLine {
        usage: "midi device <virtual>",
        summary: "Disconnect virtual device from its real input",
        column: 30,
    },
    HelpLine {
        usage: "midi disconnect",
        summary: "Stop all MIDI connections",
        column: 30,
    },
    HelpLine {
        usage: "midi stats [reset]",
        summary: "Show or reset MIDI event counters",
        column: 30,
    },
    HelpLine {
        usage: "midi transpose [<offset>]",
        summary: "Set or show global MIDI transpose in semitones",
        column: 30,
    },
    HelpLine {
        usage: "midi disconnect <virtual> <id> [ch]",
        summary: "Disconnect one MIDI connection",
        column: 37,
    },
    HelpLine {
        usage: "audio list",
        summary: "List audio output devices",
        column: 30,
    },
    HelpLine {
        usage: "backend list",
        summary: "List available audio backends",
        column: 30,
    },
    HelpLine {
        usage: "audio connect <id>",
        summary: "Connect plugin output to the current audio device",
        column: 30,
    },
    HelpLine {
        usage: "audio device <name|index>",
        summary: "Set the current audio output device (restarts stream)",
        column: 30,
    },
    HelpLine {
        usage: "audio disconnect [id]",
        summary: "Disconnect audio (one or all)",
        column: 30,
    },
    HelpLine {
        usage: "audio master <level>",
        summary: "Set master output gain",
        column: 30,
    },
    HelpLine {
        usage: "backing",
        summary: "Show backing track status",
        column: 29,
    },
    HelpLine {
        usage: "backing load <name>",
        summary: "Load a backing track (name may contain spaces)",
        column: 30,
    },
    HelpLine {
        usage: "backing unload",
        summary: "Unload the backing track",
        column: 30,
    },
    HelpLine {
        usage: "backing play",
        summary: "Start playback",
        column: 30,
    },
    HelpLine {
        usage: "backing pause",
        summary: "Pause playback",
        column: 30,
    },
    HelpLine {
        usage: "backing stop",
        summary: "Stop playback",
        column: 30,
    },
    HelpLine {
        usage: "backing begin",
        summary: "Seek to the beginning",
        column: 30,
    },
    HelpLine {
        usage: "backing seek <seconds>",
        summary: "Seek by a relative number of seconds",
        column: 30,
    },
    HelpLine {
        usage: "backing gain <level>",
        summary: "Set backing track volume (absolute dB)",
        column: 30,
    },
    HelpLine {
        usage: "disconnect all",
        summary: "Stop all audio and MIDI connections",
        column: 30,
    },
    HelpLine {
        usage: "disconnect audio",
        summary: "Stop all audio connections",
        column: 30,
    },
    HelpLine {
        usage: "disconnect midi",
        summary: "Stop all MIDI connections",
        column: 30,
    },
    HelpLine {
        usage: "exec <script> [name=value...]",
        summary: "Run a script file (relative to the config file folder), passing its parameters",
        column: 30,
    },
    HelpLine {
        usage: "session save <name>",
        summary: "Save current session (directory, or .zip if name ends in .zip)",
        column: 30,
    },
    HelpLine {
        usage: "session overwrite <name>",
        summary: "Replace an existing saved session (force)",
        column: 30,
    },
    HelpLine {
        usage: "session load <name>",
        summary: "Load a saved session (directory or .zip)",
        column: 30,
    },
    HelpLine {
        usage: "quit | exit",
        summary: "Exit the shell",
        column: 30,
    },
    HelpLine {
        usage: "plugin preset save <id> <file>",
        summary: "Save current state as a preset file",
        column: 31,
    },
    HelpLine {
        usage: "transport play",
        summary: "Start host transport (clock + VST3 context, armed plugins)",
        column: 30,
    },
    HelpLine {
        usage: "transport pause",
        summary: "Pause host transport, retaining the position",
        column: 30,
    },
    HelpLine {
        usage: "transport stop",
        summary: "Stop host transport and rewind",
        column: 30,
    },
    HelpLine {
        usage: "transport bpm <bpm>",
        summary: "Set host transport tempo (20-300 BPM)",
        column: 30,
    },
    HelpLine {
        usage: "transport time <n>/<d>",
        summary: "Set host transport time signature (e.g. 3/4, 6/8)",
        column: 30,
    },
];

/// Topics in display order. `all` lists every command; the rest are `help <topic>`.
pub(crate) const TOPICS: &[HelpTopic] = &[
    HelpTopic {
        name: "all",
        header: &["spaph - Simple Portable Audio Plugins Host", "Commands:"],
        lines: &[
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
            24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45,
            46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 57, 58, 59, 60, 61,
        ],
    },
    HelpTopic {
        name: "plugin",
        header: &["spaph - plugin commands:"],
        lines: &[
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 56, 19, 20, 21, 22,
        ],
    },
    HelpTopic {
        name: "midi",
        header: &["spaph - midi commands:"],
        lines: &[23, 24, 25, 26, 27, 28, 29, 30, 31, 32],
    },
    HelpTopic {
        name: "audio",
        header: &["spaph - audio commands:"],
        lines: &[33, 34, 35, 36, 37, 38],
    },
    HelpTopic {
        name: "backing",
        header: &["spaph - backing commands:"],
        lines: &[39, 40, 41, 42, 43, 44, 45, 46, 47],
    },
    HelpTopic {
        name: "session",
        header: &["spaph - session commands:"],
        lines: &[52, 53, 54],
    },
    HelpTopic {
        name: "disconnect",
        header: &["spaph - disconnect commands:"],
        lines: &[48, 49, 50],
    },
    HelpTopic {
        name: "exec",
        header: &["spaph - exec:"],
        lines: &[51],
    },
    HelpTopic {
        name: "transport",
        header: &["spaph - transport commands:"],
        lines: &[57, 58, 59, 60, 61],
    },
];

/// The topic names as shown in help, ending with `all` (for example
/// `plugin, midi, audio, ..., all`).
pub(crate) fn topic_names() -> String {
    TOPICS
        .iter()
        .filter(|t| t.name != "all")
        .map(|t| t.name)
        .chain(["all"])
        .collect::<Vec<_>>()
        .join(", ")
}

/// Look up a help topic by name.
pub(crate) fn topic(name: &str) -> Option<&'static HelpTopic> {
    TOPICS.iter().find(|t| t.name == name)
}

/// Render a topic exactly as the console shows it: header lines, then each command line
/// with its summary aligned at the recorded column.
pub(crate) fn render(topic: &HelpTopic) -> Vec<String> {
    let mut out: Vec<String> = topic.header.iter().map(|h| h.to_string()).collect();
    for &i in topic.lines {
        let line = &LINES[i];
        out.push(format!(
            "  {:<width$}{}",
            line.usage,
            line.summary,
            width = line.column
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch;
    use crate::plugin;
    use std::collections::BTreeSet;

    /// Top-level commands that have no help text yet.
    const UNDOCUMENTED_TOP_LEVEL: &[&str] = &["scene"];
    /// `plugin` actions that have no help text yet.
    const UNDOCUMENTED_PLUGIN_ACTIONS: &[&str] = &["arm", "available", "ready", "toggle"];

    fn first_word(usage: &str) -> &str {
        usage.split_whitespace().next().unwrap_or("")
    }

    fn second_word(usage: &str) -> Option<&str> {
        usage.split_whitespace().nth(1)
    }

    #[test]
    fn usages_are_well_formed() {
        for line in LINES {
            assert!(!line.usage.is_empty(), "empty usage");
            assert!(!line.summary.is_empty(), "empty summary for {}", line.usage);
            assert_eq!(
                line.usage.matches('<').count(),
                line.usage.matches('>').count(),
                "unbalanced <> in {}",
                line.usage
            );
            assert_eq!(
                line.usage.matches('[').count(),
                line.usage.matches(']').count(),
                "unbalanced [] in {}",
                line.usage
            );
            assert_eq!(
                line.usage,
                line.usage.trim_end(),
                "trailing space in {}",
                line.usage
            );
            assert!(
                line.column > line.usage.len(),
                "summary of {} would not be separated",
                line.usage
            );
        }
    }

    #[test]
    fn lines_are_unique_and_every_line_is_shown() {
        let mut seen = BTreeSet::new();
        for line in LINES {
            assert!(
                seen.insert((line.usage, line.summary, line.column)),
                "duplicate help line: {}",
                line.usage
            );
        }
        let shown: BTreeSet<usize> = TOPICS
            .iter()
            .flat_map(|t| t.lines.iter().copied())
            .collect();
        assert_eq!(shown.len(), LINES.len(), "every line belongs to a topic");
    }

    #[test]
    fn topic_layout_is_consistent() {
        let mut names = BTreeSet::new();
        for topic in TOPICS {
            assert!(names.insert(topic.name), "duplicate topic {}", topic.name);
            assert!(!topic.lines.is_empty(), "empty topic {}", topic.name);
            let mut seen = BTreeSet::new();
            for &i in topic.lines {
                assert!(i < LINES.len(), "{} references line {}", topic.name, i);
                assert!(seen.insert(i), "{} repeats line {}", topic.name, i);
            }
            if topic.name != "all" {
                for &i in topic.lines {
                    let group = first_word(LINES[i].usage);
                    // `backend list` is documented with the audio commands.
                    let grouped =
                        group == topic.name || (topic.name == "audio" && group == "backend");
                    assert!(
                        grouped,
                        "line '{}' is not in topic {}",
                        LINES[i].usage, topic.name
                    );
                }
            }
        }
        assert!(names.contains("all"));
    }

    #[test]
    fn all_topic_lists_every_distinct_usage() {
        let all = topic("all").expect("all topic");
        let shown: BTreeSet<&str> = all.lines.iter().map(|&i| LINES[i].usage).collect();
        let expected: BTreeSet<&str> = LINES.iter().map(|l| l.usage).collect();
        assert_eq!(shown, expected);
    }

    #[test]
    fn rendering_pads_to_the_recorded_column() {
        let topic = topic("plugin").unwrap();
        let rendered = render(topic);
        assert_eq!(rendered[0], "spaph - plugin commands:");
        for (&i, line) in topic.lines.iter().zip(&rendered[1..]) {
            let entry = &LINES[i];
            let text = line.strip_prefix("  ").expect("two-space indent");
            assert!(text.starts_with(entry.usage), "{line:?}");
            assert_eq!(
                &line[2 + entry.column..],
                entry.summary,
                "summary misplaced in {line:?}"
            );
        }
    }

    #[test]
    fn help_topic_list_comes_from_the_grammar() {
        let help = crate::help::print_help();
        let expected = format!(
            "Topics: {}, all",
            TOPICS
                .iter()
                .filter(|t| t.name != "all")
                .map(|t| t.name)
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert!(help.contains(&expected), "{help:?}");
    }

    #[test]
    fn every_documented_top_level_command_dispatches() {
        let documented: BTreeSet<&str> = LINES.iter().map(|l| first_word(l.usage)).collect();
        for name in &documented {
            if *name == "quit" {
                continue;
            }
            assert!(
                dispatch::command_handler(name).is_some(),
                "help documents '{}' but dispatch does not handle it",
                name
            );
        }
        // Every dispatched command is either documented or explicitly listed as not yet.
        let mut expected = documented;
        expected.extend(UNDOCUMENTED_TOP_LEVEL.iter().copied());
        expected.insert("exit");
        let actual: BTreeSet<&str> = dispatch::COMMANDS
            .iter()
            .map(|(name, _)| *name)
            .chain(["quit", "exit"])
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn every_documented_plugin_action_dispatches() {
        let documented: BTreeSet<&str> = LINES
            .iter()
            .filter(|l| first_word(l.usage) == "plugin")
            .filter_map(|l| second_word(l.usage))
            .collect();
        for name in &documented {
            assert!(
                plugin::action_handler(name).is_some(),
                "help documents 'plugin {}' but the dispatcher does not handle it",
                name
            );
        }
        let mut expected = documented;
        expected.extend(UNDOCUMENTED_PLUGIN_ACTIONS.iter().copied());
        let actual: BTreeSet<&str> = plugin::ACTIONS.iter().map(|(name, _)| *name).collect();
        assert_eq!(actual, expected);
    }
}
