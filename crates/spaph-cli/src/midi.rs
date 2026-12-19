//! MIDI buses, routing commands, filters, and note/channel helpers.

use crate::*;

/// Virtual MIDI buses (`midi1`..`midiN`) and their routes. Scripts and sessions only
/// ever name the virtual bus; the binding is rig-level state (like the current audio
/// device) and is never written into a session. Bindings survive `disconnect midi` and
/// session/scene loads; routes (bus -> plugin) do not.
pub(crate) fn midi_router() -> &'static MidiRouter {
    state::midi().router()
}

/// Set the number of virtual MIDI devices from the startup configuration.
pub(crate) fn init_virtual_midi_devices(count: usize) {
    midi_router().set_bus_count(count);
}

/// Resolve a `midi device` argument to a real port *name*: a numeric token is an
/// index from `midi list`; otherwise the token must match a port name exactly, or
/// as a substring of exactly one port name (case-insensitive), like `audio device`.
pub(crate) fn resolve_midi_device_token(token: &str, names: &[String]) -> std::result::Result<String, String> {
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

/// The configured virtual buses and what each is bound to (`midi list`, `midi device`).
pub(crate) fn virtual_midi_lines() -> Vec<String> {
    let router = midi_router();
    let mut lines = vec!["virtual midi devices:".to_string()];
    let count = router.bus_count();
    if count == 0 {
        lines.push("  (none configured)".to_string());
        return lines;
    }
    for i in 1..=count {
        let name = format!("midi{i}");
        match router.binding(&name) {
            Some(device) => lines.push(format!("  [{name}] \"{device}\"")),
            None => lines.push(format!("  [{name}] (not connected)")),
        }
    }
    lines
}

pub(crate) fn midi_name(ev: &MidiEvent) -> String {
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

pub(crate) fn midi_listen(port: &str, channel: Option<u8>) -> CommandOutput {
    let port = port.to_string();
    CommandOutput::Live(Box::new(move |emit| {
        let listener = if let Ok(idx) = port.parse::<usize>() {
            spaph_midi::open_input(idx)
        } else {
            spaph_midi::open_input_by_name(&port)
        };
        let listener = match listener {
            Ok(l) => l,
            Err(e) => return Err(CommandError::warning(format!("error: {}", e))),
        };
        emit(&format!("Listening on '{}'. Press Enter to stop.", port));
        let stop = Arc::new(AtomicBool::new(false));
        let (event_tx, event_rx) = std::sync::mpsc::channel::<String>();
        let stop_worker = stop.clone();
        let worker = std::thread::spawn(move || {
            while !stop_worker.load(Ordering::Relaxed) {
                let res = listener.rx.recv_timeout(Duration::from_millis(100));
                match res {
                    Ok(ev) => {
                        if midi_matches(&ev.data, channel)
                            && event_tx.send(midi_name(&ev)).is_err()
                        {
                            break;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(_) => {}
                }
            }
        });
        // Wait for Enter on a helper thread so MIDI events can be emitted while waiting.
        let entered = Arc::new(AtomicBool::new(false));
        let entered_reader = entered.clone();
        let input = std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = std::io::stdin().read_line(&mut buf);
            entered_reader.store(true, Ordering::Relaxed);
        });
        while !entered.load(Ordering::Relaxed) {
            match event_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => emit(&line),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    while !entered.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        let _ = worker.join();
        let _ = input.join();
        emit("stopped.");
        Ok(())
    }))
}

pub(crate) fn parse_midi_channel(s: &str) -> std::result::Result<u8, String> {
    match s.parse::<u8>() {
        Ok(c) if (1..=16).contains(&c) => Ok(c),
        _ => Err(format!("midi channel must be 1..=16, got '{}'", s)),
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
pub(crate) fn parse_note(s: &str) -> Option<u8> {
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
pub(crate) fn parse_note_range(s: &str) -> Option<(u8, u8)> {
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

/// Connect a virtual MIDI device (`midi1`..) to a plugin. The bus must be configured and
/// bound (`midi device <bus> <device>`). The route is stored under the bus name, so
/// sessions only ever contain the virtual name, never a real device name.
pub(crate) fn midi_connect(
    bus: String,
    plugin_id: u32,
    channel: Option<u8>,
    note_range: Option<(u8, u8)>,
    event_filter: MidiEventFilter,
    transpose: Option<i8>,
) -> CommandResult {
    let queue = manager().lock().unwrap().get_midi_queue(plugin_id);
    let Some(queue) = queue else {
        return Err(CommandError::failed(format!("plugin {} not found", plugin_id)));
    };
    let spec = RouteSpec {
        bus: bus.clone(),
        plugin_id,
        queue,
        channel,
        note_range,
        event_filter,
        transpose,
    };
    match midi_router().connect(spec) {
        Ok(Connected::Added { device }) => Ok(vec![format!(
            "midi connected (virtual device {} via '{}') to plugin {}",
            bus, device, plugin_id
        )].to_output()),
        Ok(Connected::Updated) => Ok(vec![format!(
            "midi connection updated (port {}) for plugin {}",
            bus, plugin_id
        )].to_output()),
        Err(ConnectError::Bus(m)) => Err(CommandError::failed(m)),
        Err(ConnectError::Open(m)) => Err(CommandError::failed(format!("error: {}", m))),
        Err(ConnectError::Conflict(m)) => Err(CommandError::warning(format!("warning: {}", m))),
    }
}

/// Bind `bus` to the real device `device` (a port name) and move its routes onto it.
pub(crate) fn bind_virtual_midi_device(bus: &str, device: &str) -> CommandResult {
    midi_router()
        .bind(bus, device)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec![format!("virtual midi device {} connected to '{}'", bus, device)].to_output())
}

/// Stop every route. Bindings are rig state and are kept.
pub(crate) fn disconnect_all_midi() {
    midi_router().disconnect_all();
}

/// Stop the routes matching `filter`, reporting the outcome as `midi disconnect` does.
pub(crate) fn disconnect_midi_routes(filter: RouteFilter) -> CommandResult {
    midi_router()
        .disconnect(&filter)
        .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
    Ok(vec!["midi disconnected".to_string()].to_output())
}

/// Stop a plugin's MIDI routes (unload, or return to the pool). A plugin with no MIDI
/// input has nothing to stop, which is not an error here.
pub(crate) fn disconnect_plugin_routes(plugin_id: u32) {
    let _ = midi_router().disconnect(&RouteFilter {
        plugin_id: Some(plugin_id),
        ..Default::default()
    });
}

/// `midi <list|listen|connect|disconnect|device|stats|transpose> ...`
pub(crate) fn run_midi(parts: &[String]) -> CommandResult {
    if parts.len() < 2 {
        return Err(CommandError::failed(
            "usage: midi <list|listen|connect|disconnect|device|stats|transpose> ...".to_string(),
        ));
    }
    match parts[1].as_str() {
        "list" => {
            let mut out = virtual_midi_lines();
            out.push("midi input ports:".to_string());
            match spaph_midi::list_input_ports() {
                Ok(ports) => {
                    if ports.is_empty() {
                        out.push("(no midi input ports)".to_string());
                    }
                    out.extend(
                        ports
                            .iter()
                            .enumerate()
                            .map(|(i, p)| format!("  [{}] {}", i, p)),
                    );
                    Ok(out.to_output())
                }
                Err(e) => Err(CommandError::failed(format!("error: {}", e)).with_output(out)),
            }
        }
        "listen" => {
            if parts.len() < 3 {
                return Err(CommandError::failed(
                    "usage: midi listen <virtual-device> [midi_channel]".to_string(),
                ));
            }
            let ch = if parts.len() >= 4 {
                Some(parse_midi_channel(&parts[3]).map_err(CommandError::failed)?)
            } else {
                None
            };
            if state::execution().in_script() || state::execution().in_osc() {
                return Err(CommandError::warning(
                    "warning: 'midi listen' is interactive only; skipped in script or over OSC"
                        .to_string(),
                ));
            }
            let device = midi_router()
                .bound_device(&parts[2])
                .map_err(CommandError::failed)?;
            Ok(midi_listen(&device, ch))
        }
        "connect" => {
            if parts.len() < 4 {
                return Err(CommandError::failed(
                    "usage: midi connect <virtual-device> <plugin> [only <range>] [channel] [NOCC|CC|ALL]"
                        .to_string(),
                ));
            }
            let Some(pid) = resolve_plugin_arg(&parts[3]) else {
                return Err(CommandError::failed("invalid plugin id or alias".to_string()));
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
            midi_connect(parts[2].clone(), pid, channel, note_range, event_filter, transpose)
        }
        "stats" => {
            if parts.len() >= 3 && parts[2] == "reset" {
                spaph_types::midi_stats::reset();
                return Ok(vec!["midi stats reset".to_string()].to_output());
            }
            let s = spaph_types::midi_stats::snapshot();
            Ok(vec![
                "midi events (all connections, since start or last reset):".to_string(),
                format!("  received  {:>10}  from input ports", s.received),
                format!("  filtered  {:>10}  rejected by channel filter", s.filtered),
                format!("  queued    {:>10}  waiting for a plugin", s.queued),
                format!("  delivered {:>10}  handed to plugins", s.delivered),
                format!(
                    "  deferred  {:>10}  audio blocks that waited for a busy plugin",
                    s.deferred
                ),
                format!(
                    "  pending   {:>10}  queued but not yet delivered",
                    s.queued.saturating_sub(s.delivered)
                ),
                format!("  note-on   {:>10}  delivered", s.note_on),
                format!("  note-off  {:>10}  delivered", s.note_off),
                format!(
                    "  held      {:>10}  note-on minus note-off (0 when all keys are released)",
                    s.note_on as i64 - s.note_off as i64
                ),
            ].to_output())
        }
        "transpose" => {
            if parts.len() == 2 {
                Ok(vec![format!(
                    "midi transpose: {}",
                    midi_router().global_transpose()
                )].to_output())
            } else if parts.len() == 3 {
                match parts[2].parse::<i8>() {
                    Ok(offset) => {
                        midi_router().set_global_transpose(offset);
                        Ok(vec![format!("midi transpose set to {}", offset)].to_output())
                    }
                    Err(_) => Err(CommandError::failed(
                        "usage: midi transpose <offset>".to_string(),
                    )),
                }
            } else {
                Err(CommandError::failed(
                    "usage: midi transpose [<offset>]".to_string(),
                ))
            }
        }
        "device" => {
            if parts.len() == 2 {
                return Ok(virtual_midi_lines().to_output());
            }
            let bus = &parts[2];
            midi_router().check_bus(bus).map_err(CommandError::failed)?;
            if parts.len() == 3 {
                // midi device <bus> -> disconnect the bus from its device
                return Ok(CommandOutput::Lines(if midi_router().unbind(bus) {
                    vec![format!("virtual midi device {} disconnected", bus)]
                } else {
                    vec![format!(
                        "virtual midi device {} is not connected to a device",
                        bus
                    )]
                }));
            }
            // midi device <bus> <device...> -> bind (rest of line, like `audio device`)
            let token = parts[3..].join(" ");
            let names = spaph_midi::list_input_ports()
                .map_err(|e| CommandError::failed(format!("error: {}", e)))?;
            let name = resolve_midi_device_token(&token, &names).map_err(CommandError::failed)?;
            bind_virtual_midi_device(bus, &name)
        }
        "disconnect" => {
            if parts.len() == 2 {
                // midi disconnect (no args) -> disconnect all MIDI (bindings are kept)
                disconnect_all_midi();
                return Ok(vec!["midi disconnected".to_string()].to_output());
            }
            if parts.len() == 4 || parts.len() == 5 {
                // midi disconnect <virtual-device> <id> [channel]
                let port = &parts[2];
                midi_router().check_bus(port).map_err(CommandError::failed)?;
                let pid = resolve_plugin_arg(&parts[3])
                    .ok_or_else(|| CommandError::failed("invalid plugin id or alias".to_string()))?;
                let channel = if parts.len() == 5 {
                    Some(parse_midi_channel(&parts[4]).map_err(CommandError::failed)?)
                } else {
                    None
                };
                return disconnect_midi_routes(RouteFilter {
                    bus: Some(port.clone()),
                    plugin_id: Some(pid),
                    channel,
                });
            }
            Err(CommandError::failed(
                "usage: midi disconnect [<virtual-device> <plugin_id> [channel]]".to_string(),
            ))
        }
        other => Err(CommandError::failed(format!("unknown midi action: {}", other))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spaph_midi_router::is_virtual_midi_device;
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
}
