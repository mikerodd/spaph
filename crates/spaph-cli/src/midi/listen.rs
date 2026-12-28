//! Interactive `midi listen` echo loop.

use super::*;
use spaph_midi::MidiEvent;
use spaph_midi_router::midi_matches;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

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
                        if midi_matches(&ev.data, channel) && event_tx.send(midi_name(&ev)).is_err()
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
