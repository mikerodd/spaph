mod app;
mod audio;
mod backing;
mod catalog;
mod command;
mod console;
mod dispatch;
mod help;
mod plugin;
mod midi;
mod session;
mod scene;
mod state;
#[cfg(feature = "web")]
mod web;

use clap::{Parser, ValueEnum};
use audio::*;
use backing::*;
use plugin::*;
use catalog::*;
use command::*;
use console::*;
use dispatch::*;
pub(crate) use app::*;
pub(crate) use midi::*;
pub(crate) use session::*;
pub(crate) use scene::*;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
use spaph_config::{Config, Overrides, ScriptLine};
use spaph_core::PluginIdentity;
use spaph_midi::{self, MidiEvent};
use spaph_midi_router::{
    ConnectError, Connected, MidiRouter, RouteFilter, RouteSpec, midi_matches,
};
use spaph_types::MidiEventFilter;
use spaph_types::{Result, SpaphError};
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Binary entry point: delegates to the CLI application.
pub fn main() {
    app::run_main();
}

#[cfg(test)]
mod tests {
    use super::{
        is_quit_command, match_device, parse_midi_channel, parse_note, parse_note_range,
        resolve_midi_device_token, split_args,
    };
    use spaph_midi_router::is_virtual_midi_device;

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
