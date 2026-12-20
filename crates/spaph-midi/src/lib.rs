//! MIDI input/output support for spaph, built on `midir`.

use midir::MidiInput;
use spaph_types::{Result, SpaphError};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

pub use spaph_types::MidiEvent;

/// How long `list_input_ports` / `list_output_ports` may block before giving up.
/// On Windows the WinMM (and WinRT) backend can hang indefinitely when there are
/// no input ports, so enumeration runs in a worker thread with this timeout.
const PORT_ENUM_TIMEOUT: Duration = Duration::from_secs(2);

/// Enumerate input port names in a worker thread so a blocked backend cannot freeze
/// the caller (and the whole CLI/web server) indefinitely.
pub fn list_input_ports() -> Result<Vec<String>> {
    let (tx, rx) = mpsc::channel::<Result<Vec<String>>>();
    std::thread::spawn(move || {
        let _ = tx.send(enumerate_input_ports());
    });
    match rx.recv_timeout(PORT_ENUM_TIMEOUT) {
        Ok(res) => res,
        Err(_) => Err(SpaphError::Audio(
            "midi input enumeration timed out (no response from the MIDI backend)".into(),
        )),
    }
}

fn enumerate_input_ports() -> Result<Vec<String>> {
    let input = MidiInput::new("spaph").map_err(|e| SpaphError::Audio(e.to_string()))?;
    let ports = input.ports();
    let mut names = Vec::with_capacity(ports.len());
    for p in ports.iter() {
        // Guard each port_name call: one failing port must not abort the whole list.
        let name = input.port_name(p).unwrap_or_else(|_| "<unknown>".into());
        names.push(name);
    }
    Ok(names)
}

/// Enumerate output port names in a worker thread (see `list_input_ports`).
pub fn list_output_ports() -> Result<Vec<String>> {
    let (tx, rx) = mpsc::channel::<Result<Vec<String>>>();
    std::thread::spawn(move || {
        let _ = tx.send(enumerate_output_ports());
    });
    match rx.recv_timeout(PORT_ENUM_TIMEOUT) {
        Ok(res) => res,
        Err(_) => Err(SpaphError::Audio(
            "midi output enumeration timed out (no response from the MIDI backend)".into(),
        )),
    }
}

fn enumerate_output_ports() -> Result<Vec<String>> {
    let output = midir::MidiOutput::new("spaph").map_err(|e| SpaphError::Audio(e.to_string()))?;
    let ports = output.ports();
    let mut names = Vec::with_capacity(ports.len());
    for p in ports.iter() {
        let name = output.port_name(p).unwrap_or_else(|_| "<unknown>".into());
        names.push(name);
    }
    Ok(names)
}

/// Resolve a `midi device` argument to a real port *name*: a numeric token is an
/// index from `midi list`; otherwise the token must match a port name exactly, or
/// as a substring of exactly one port name (case-insensitive), like `audio device`.
pub fn resolve_midi_device_token(
    token: &str,
    names: &[String],
) -> std::result::Result<String, String> {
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

pub struct MidiListener {
    pub rx: Receiver<MidiEvent>,
    _conn: midir::MidiInputConnection<Sender<MidiEvent>>,
}

impl MidiListener {
    pub fn recv_timeout(&self, dur: std::time::Duration) -> Option<MidiEvent> {
        self.rx.recv_timeout(dur).ok()
    }
}

pub fn open_input(index: usize) -> Result<MidiListener> {
    let input = MidiInput::new("spaph").map_err(|e| SpaphError::Audio(e.to_string()))?;
    let ports = input.ports();
    let port = ports
        .get(index)
        .ok_or_else(|| SpaphError::Audio(format!("no midi input port at index {}", index)))?;
    let (tx, rx) = mpsc::channel::<MidiEvent>();
    let conn = input
        .connect(
            port,
            "spaph-in",
            move |timestamp, message, sender| {
                // trace
                if !message.is_empty() {
                    let st = message[0];
                    let ch = (st & 0x0F) + 1;
                    let kind = match st & 0xF0 {
                        0x90 => {
                            if message.get(2).copied().unwrap_or(0) == 0 {
                                "NoteOff"
                            } else {
                                "NoteOn "
                            }
                        }
                        0x80 => "NoteOff",
                        0xB0 => "CC     ",
                        0xC0 => "ProgChg",
                        0xE0 => "PitchB ",
                        _ => "Other  ",
                    };
                    let note = message.get(1).copied().unwrap_or(0);
                    tracing::debug!(
                        "MIDI IN: {} ch={} note={} data={:?}",
                        kind,
                        ch,
                        note,
                        message
                    );
                }
                let _ = sender.send(MidiEvent {
                    timestamp,
                    data: message.to_vec(),
                });
            },
            tx.clone(),
        )
        .map_err(|e| SpaphError::Audio(e.to_string()))?;
    Ok(MidiListener { rx, _conn: conn })
}

pub fn open_input_by_name(name: &str) -> Result<MidiListener> {
    let input = MidiInput::new("spaph").map_err(|e| SpaphError::Audio(e.to_string()))?;
    let ports = input.ports();
    let mut found = None;
    for p in ports.iter() {
        if let Ok(pname) = input.port_name(p) {
            if pname == name {
                found = Some(p.clone());
                break;
            }
        }
    }
    let port =
        found.ok_or_else(|| SpaphError::Audio(format!("midi input port not found: {}", name)))?;
    let (tx, rx) = mpsc::channel::<MidiEvent>();
    let conn = input
        .connect(
            &port,
            "spaph-in",
            move |timestamp, message, sender| {
                if !message.is_empty() {
                    let st = message[0];
                    let ch = (st & 0x0F) + 1;
                    let kind = match st & 0xF0 {
                        0x90 => {
                            if message.get(2).copied().unwrap_or(0) == 0 {
                                "NoteOff"
                            } else {
                                "NoteOn "
                            }
                        }
                        0x80 => "NoteOff",
                        0xB0 => "CC     ",
                        0xC0 => "ProgChg",
                        0xE0 => "PitchB ",
                        _ => "Other  ",
                    };
                    let note = message.get(1).copied().unwrap_or(0);
                    tracing::debug!(
                        "MIDI IN: {} ch={} note={} data={:?}",
                        kind,
                        ch,
                        note,
                        message
                    );
                }
                let _ = sender.send(MidiEvent {
                    timestamp,
                    data: message.to_vec(),
                });
            },
            tx.clone(),
        )
        .map_err(|e| SpaphError::Audio(e.to_string()))?;
    Ok(MidiListener { rx, _conn: conn })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn midi_event_debug() {
        let ev = MidiEvent {
            timestamp: 1,
            data: vec![0x90, 60, 100],
        };
        let s = format!("{:?}", ev);
        assert!(s.contains("144"));
    }

    #[test]
    fn list_input_ports_returns_within_bounded_time() {
        let start = Instant::now();
        let _ = list_input_ports();
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(5),
            "list_input_ports took {:?}, expected < 5s",
            elapsed
        );
    }

    #[test]
    fn list_output_ports_returns_within_bounded_time() {
        let start = Instant::now();
        let _ = list_output_ports();
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(5),
            "list_output_ports took {:?}, expected < 5s",
            elapsed
        );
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
