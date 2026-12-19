//! Process-global MIDI event counters (diagnostics for lost or delayed events).
//!
//! Shared by the MIDI router (which feeds them) and the audio graph (which reports
//! deferred deliveries), so they live in the base crate instead of the audio engine.

use crate::MidiEvent;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

static RECEIVED: AtomicU64 = AtomicU64::new(0);
static FILTERED: AtomicU64 = AtomicU64::new(0);
static QUEUED: AtomicU64 = AtomicU64::new(0);
static DELIVERED: AtomicU64 = AtomicU64::new(0);
static DEFERRED: AtomicU64 = AtomicU64::new(0);
static NOTE_ON: AtomicU64 = AtomicU64::new(0);
static NOTE_OFF: AtomicU64 = AtomicU64::new(0);

/// A MIDI message arrived from an input port (before channel filtering).
pub fn on_received() {
    RECEIVED.fetch_add(1, Relaxed);
}
/// A message was rejected by the channel filter.
pub fn on_filtered() {
    FILTERED.fetch_add(1, Relaxed);
}
/// A message was placed in a plugin's queue.
pub fn on_queued() {
    QUEUED.fetch_add(1, Relaxed);
}
/// Messages were handed to a plugin during an audio block; note-on and note-off are
/// counted separately so a stuck note shows up as more note-ons than note-offs.
pub fn on_delivered(events: &[MidiEvent]) {
    DELIVERED.fetch_add(events.len() as u64, Relaxed);
    for ev in events {
        let status = ev.data.first().copied().unwrap_or(0);
        let velocity = ev.data.get(2).copied().unwrap_or(0);
        match status & 0xF0 {
            0x90 if velocity > 0 => {
                NOTE_ON.fetch_add(1, Relaxed);
            }
            0x90 | 0x80 => {
                NOTE_OFF.fetch_add(1, Relaxed);
            }
            _ => {}
        }
    }
}
/// An audio block found a plugin busy; its queued events were kept for the next block.
pub fn on_deferred() {
    DEFERRED.fetch_add(1, Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub received: u64,
    pub filtered: u64,
    pub queued: u64,
    pub delivered: u64,
    pub deferred: u64,
    pub note_on: u64,
    pub note_off: u64,
}

pub fn snapshot() -> Snapshot {
    Snapshot {
        received: RECEIVED.load(Relaxed),
        filtered: FILTERED.load(Relaxed),
        queued: QUEUED.load(Relaxed),
        delivered: DELIVERED.load(Relaxed),
        deferred: DEFERRED.load(Relaxed),
        note_on: NOTE_ON.load(Relaxed),
        note_off: NOTE_OFF.load(Relaxed),
    }
}

pub fn reset() {
    for c in [
        &RECEIVED, &FILTERED, &QUEUED, &DELIVERED, &DEFERRED, &NOTE_ON, &NOTE_OFF,
    ] {
        c.store(0, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_count_and_reset() {
        // Counters are process-wide; tests touching them run one at a time.
        reset();
        on_received();
        on_received();
        on_filtered();
        on_queued();
        let ev = |data: &[u8]| MidiEvent {
            timestamp: 0,
            data: data.to_vec(),
        };
        on_delivered(&[
            ev(&[0x90, 60, 100]), // note on
            ev(&[0x90, 60, 0]),   // note on with velocity 0 is a note off
            ev(&[0x81, 62, 40]),  // note off, channel 2
        ]);
        on_deferred();
        let s = snapshot();
        assert_eq!(
            s,
            Snapshot {
                received: 2,
                filtered: 1,
                queued: 1,
                delivered: 3,
                deferred: 1,
                note_on: 1,
                note_off: 2,
            }
        );
        reset();
        assert_eq!(snapshot().received, 0);
    }
}
