//! `midi connect` argument parsing and routing.

use super::*;

pub(super) fn run_midi_connect(parts: &[String]) -> CommandResult {
    if parts.len() < 4 {
        return Err(CommandError::failed(
            "usage: midi connect <virtual-device> <plugin> [only <range>] [channel] [NOCC|CC|ALL]"
                .to_string(),
        ));
    }
    let Some(pid) = resolve_plugin_arg(&parts[3]) else {
        return Err(CommandError::failed(
            "invalid plugin id or alias".to_string(),
        ));
    };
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
        return Err(CommandError::failed(
            "usage: midi connect <virtual-device> <plugin> [only <range>] [channel] [NOCC|CC|ALL] [transpose <offset>]"
                .to_string(),
        ));
    }
    midi_connect(
        parts[2].clone(),
        pid,
        channel,
        note_range,
        event_filter,
        transpose,
    )
}
