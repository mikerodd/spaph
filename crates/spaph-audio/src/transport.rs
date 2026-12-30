//! Host transport: tempo engine state, MIDI clock generation, and the
//! process-wide instance shared by the audio thread and the adapters.
//!
//! The tempo/position arithmetic lives in the `midi_clock_sync` crate; this
//! module adds the realtime bytes derived from it (Start/Continue/Stop on
//! transitions, one Timing Clock tick per 1/24 beat while playing) and the
//! snapshot the audio loop hands to plugins as their transport context.
//! Play/pause/stop/tempo commands only touch this state: the audio callback
//! applies them on the next block, together with the bytes they queued.

use std::sync::{Mutex, OnceLock};

/// MIDI Timing Clock ticks per beat (standard MIDI clock resolution).
pub const MIDI_CLOCK_PPQN: f64 = 24.0;
/// MIDI Start realtime byte: play from the beginning.
pub const MIDI_CLOCK_START: u8 = 0xFA;
/// MIDI Continue realtime byte: resume after a pause.
pub const MIDI_CLOCK_CONTINUE: u8 = 0xFB;
/// MIDI Stop realtime byte: halt (position retained on pause, reset on stop).
pub const MIDI_CLOCK_STOP: u8 = 0xFC;
/// MIDI Timing Clock realtime byte.
pub const MIDI_CLOCK_TICK: u8 = 0xF8;

/// Slowest accepted transport tempo.
pub const TRANSPORT_BPM_MIN: f64 = 20.0;
/// Fastest accepted transport tempo.
pub const TRANSPORT_BPM_MAX: f64 = 300.0;
/// Transport tempo before any `transport bpm` command.
pub const TRANSPORT_BPM_DEFAULT: f64 = 120.0;
/// Time-signature numerator before any `transport time` command.
pub const TRANSPORT_TIME_NUMERATOR_DEFAULT: i32 = 4;
/// Time-signature denominator before any `transport time` command.
pub const TRANSPORT_TIME_DENOMINATOR_DEFAULT: i32 = 4;

/// Whether `denominator` is a usable time-signature denominator (the VST3
/// set: whole through thirty-second notes). Mirrors
/// `vst3_host::transport::TimeSignature::is_valid_denominator`.
pub fn is_valid_time_denominator(denominator: i32) -> bool {
    matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32)
}

/// Whether `(numerator, denominator)` is a usable time signature.
pub fn is_valid_time_signature(numerator: i32, denominator: i32) -> bool {
    numerator > 0 && is_valid_time_denominator(denominator)
}

/// Transport state, named like the backing player's states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportState {
    Stopped,
    Playing,
    Paused,
}

impl TransportState {
    /// Display name (`Stopped`, `Playing`, `Paused`).
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
        }
    }
}

/// A point-in-time view of the transport, as applied by the audio loop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransportSnapshot {
    pub state: TransportState,
    pub bpm: f64,
    pub time_signature_numerator: i32,
    pub time_signature_denominator: i32,
    pub position_beats: f64,
    pub position_samples: u64,
    /// Increments on every accepted command; see `TransportContext::version`.
    pub version: u64,
}

/// The tempo engine plus the realtime byte queued by the last command.
///
/// Pure state machine: `advance` is called once per audio block and returns
/// the bytes to deliver to every graph plugin for that block (the queued
/// transition byte first, then any Timing Clock ticks that came due).
pub struct ClockEngine {
    inner: midi_clock_sync::Transport,
    pending: Option<u8>,
    time_signature_numerator: i32,
    time_signature_denominator: i32,
    version: u64,
}

impl ClockEngine {
    pub fn new(bpm: f64, sample_rate: f64) -> Self {
        Self {
            inner: midi_clock_sync::Transport::new(bpm, sample_rate),
            pending: None,
            time_signature_numerator: TRANSPORT_TIME_NUMERATOR_DEFAULT,
            time_signature_denominator: TRANSPORT_TIME_DENOMINATOR_DEFAULT,
            version: 0,
        }
    }

    /// Point the tempo math at a new stream sample rate.
    pub fn set_sample_rate(&mut self, sample_rate: f64) {
        if sample_rate.is_finite() && sample_rate > 0.0 {
            self.inner.sample_rate = sample_rate;
        }
    }

    pub fn snapshot(&self) -> TransportSnapshot {
        use midi_clock_sync::TransportState as Engine;
        TransportSnapshot {
            state: match self.inner.state {
                Engine::Playing => TransportState::Playing,
                Engine::Paused => TransportState::Paused,
                Engine::Stopped => TransportState::Stopped,
            },
            bpm: self.inner.bpm,
            time_signature_numerator: self.time_signature_numerator,
            time_signature_denominator: self.time_signature_denominator,
            position_beats: self.inner.current_beats(),
            position_samples: self.inner.sample_pos,
            version: self.version,
        }
    }

    /// Start or resume. Queues Start from stopped, Continue from paused;
    /// a no-op while already playing.
    pub fn play(&mut self) {
        use midi_clock_sync::TransportState as Engine;
        match self.inner.state {
            Engine::Playing => {}
            Engine::Paused => {
                self.inner.play();
                self.pending = Some(MIDI_CLOCK_CONTINUE);
                self.version += 1;
            }
            Engine::Stopped => {
                self.inner.play();
                self.pending = Some(MIDI_CLOCK_START);
                self.version += 1;
            }
        }
    }

    /// Halt with the position retained. A no-op unless playing.
    pub fn pause(&mut self) {
        use midi_clock_sync::TransportState as Engine;
        if self.inner.state == Engine::Playing {
            self.inner.pause();
            self.pending = Some(MIDI_CLOCK_STOP);
            self.version += 1;
        }
    }

    /// Halt and rewind to the beginning. A no-op when already stopped at 0.
    pub fn stop(&mut self) {
        use midi_clock_sync::TransportState as Engine;
        if self.inner.state == Engine::Stopped && self.inner.sample_pos == 0 {
            return;
        }
        let was_running = self.inner.state != Engine::Stopped;
        self.inner.stop();
        if was_running {
            self.pending = Some(MIDI_CLOCK_STOP);
        }
        self.version += 1;
    }

    /// Set the tempo. Out-of-range values are ignored (callers validate and
    /// report them); setting the current tempo is a no-op.
    pub fn set_bpm(&mut self, bpm: f64) {
        if bpm.is_finite()
            && (TRANSPORT_BPM_MIN..=TRANSPORT_BPM_MAX).contains(&bpm)
            && bpm != self.inner.bpm
        {
            self.inner.bpm = bpm;
            self.version += 1;
        }
    }

    /// Set the time signature. Invalid signatures are ignored (callers
    /// validate and report them); setting the current signature is a no-op.
    /// Unlike tempo, the signature also re-derives bar positions in plugins,
    /// so a change bumps `version` even while paused or stopped.
    pub fn set_time_signature(&mut self, numerator: i32, denominator: i32) {
        if is_valid_time_signature(numerator, denominator)
            && (numerator != self.time_signature_numerator
                || denominator != self.time_signature_denominator)
        {
            self.time_signature_numerator = numerator;
            self.time_signature_denominator = denominator;
            self.version += 1;
        }
    }

    /// Advance by one audio block; returns the realtime bytes due for it.
    pub fn advance(&mut self, frames: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        if let Some(byte) = self.pending.take() {
            bytes.push(byte);
        }
        let before = self.inner.current_beats();
        self.inner.process_block(frames);
        if self.inner.state == midi_clock_sync::TransportState::Playing {
            let after = self.inner.current_beats();
            // The epsilon keeps exact-boundary landings (e.g. one minute at
            // 120 BPM = 2880 ticks) from losing their last tick to float error.
            let tick_index = |beats: f64| (beats * MIDI_CLOCK_PPQN + 1e-6).floor();
            let due = (tick_index(after) - tick_index(before)).max(0.0) as usize;
            bytes.extend(std::iter::repeat_n(MIDI_CLOCK_TICK, due));
        }
        bytes
    }
}

static ENGINE: OnceLock<Mutex<ClockEngine>> = OnceLock::new();

fn engine() -> &'static Mutex<ClockEngine> {
    ENGINE.get_or_init(|| {
        Mutex::new(ClockEngine::new(
            TRANSPORT_BPM_DEFAULT,
            crate::device::get_sample_rate() as f64,
        ))
    })
}

fn lock_engine() -> std::sync::MutexGuard<'static, ClockEngine> {
    engine()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Current transport snapshot (state, tempo, position, applied version).
pub fn transport_snapshot() -> TransportSnapshot {
    lock_engine().snapshot()
}

/// Start or resume the transport; returns the new snapshot.
pub fn transport_play() -> TransportSnapshot {
    let mut engine = lock_engine();
    engine.play();
    engine.snapshot()
}

/// Pause the transport (position retained); returns the new snapshot.
pub fn transport_pause() -> TransportSnapshot {
    let mut engine = lock_engine();
    engine.pause();
    engine.snapshot()
}

/// Stop the transport and rewind; returns the new snapshot.
pub fn transport_stop() -> TransportSnapshot {
    let mut engine = lock_engine();
    engine.stop();
    engine.snapshot()
}

/// Set the transport tempo in BPM; returns the new snapshot. Values outside
/// [`TRANSPORT_BPM_MIN`]..=[`TRANSPORT_BPM_MAX`] leave the tempo unchanged.
pub fn transport_set_bpm(bpm: f64) -> TransportSnapshot {
    let mut engine = lock_engine();
    engine.set_bpm(bpm);
    engine.snapshot()
}

/// Set the transport time signature; returns the new snapshot. Invalid
/// signatures leave the current one unchanged.
pub fn transport_set_time_signature(numerator: i32, denominator: i32) -> TransportSnapshot {
    let mut engine = lock_engine();
    engine.set_time_signature(numerator, denominator);
    engine.snapshot()
}

/// Point the transport at the running stream's sample rate.
pub fn transport_set_sample_rate(sample_rate: f64) {
    lock_engine().set_sample_rate(sample_rate);
}

/// Advance the transport by one audio block. Returns the realtime bytes due
/// for the block and the snapshot to apply to plugins as their context.
pub fn advance_transport(frames: u64) -> (Vec<u8>, TransportSnapshot) {
    let mut engine = lock_engine();
    let bytes = engine.advance(frames);
    let snapshot = engine.snapshot();
    (bytes, snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48000.0;
    const BLOCK: u64 = 512;

    fn playing_engine() -> ClockEngine {
        let mut engine = ClockEngine::new(120.0, SR);
        engine.play();
        engine
    }

    /// Feed `seconds` of audio in BLOCK-sized blocks, counting tick bytes.
    fn run_for(engine: &mut ClockEngine, seconds: f64) -> (Vec<u8>, usize) {
        let frames_total = (SR * seconds) as u64;
        let (mut first, mut ticks) = (Vec::new(), 0usize);
        let mut fed = 0u64;
        while fed < frames_total {
            let n = BLOCK.min(frames_total - fed);
            let bytes = engine.advance(n);
            if first.is_empty() {
                first = bytes.clone();
            }
            ticks += bytes.iter().filter(|b| **b == MIDI_CLOCK_TICK).count();
            fed += n;
        }
        (first, ticks)
    }

    #[test]
    fn play_from_stop_queues_start_byte() {
        let mut engine = ClockEngine::new(120.0, SR);
        engine.play();
        let bytes = engine.advance(BLOCK);
        assert_eq!(bytes.first(), Some(&MIDI_CLOCK_START), "{bytes:?}");
        assert_eq!(engine.snapshot().state, TransportState::Playing);
    }

    #[test]
    fn ticks_are_24_per_beat() {
        // 120 BPM for 60 s = 120 beats = 2880 ticks.
        let mut engine = playing_engine();
        let (_, ticks) = run_for(&mut engine, 60.0);
        assert_eq!(ticks, 2880, "ticks over one minute at 120 BPM");
        let snap = engine.snapshot();
        assert!((snap.position_beats - 120.0).abs() < 1e-6, "{snap:?}");
    }

    #[test]
    fn ticks_scale_with_tempo() {
        // 60 BPM for 10 s = 10 beats = 240 ticks.
        let mut engine = ClockEngine::new(60.0, SR);
        engine.play();
        let (_, ticks) = run_for(&mut engine, 10.0);
        assert_eq!(ticks, 240, "ticks over 10 s at 60 BPM");
    }

    #[test]
    fn pause_holds_position_and_silences_ticks() {
        let mut engine = playing_engine();
        run_for(&mut engine, 1.0);
        let before = engine.snapshot();
        engine.pause();
        let bytes = engine.advance(BLOCK);
        assert_eq!(bytes, vec![MIDI_CLOCK_STOP], "{bytes:?}");
        for _ in 0..10 {
            assert!(engine.advance(BLOCK).is_empty());
        }
        let after = engine.snapshot();
        assert_eq!(after.state, TransportState::Paused);
        assert_eq!(after.position_samples, before.position_samples);
        assert!(
            (after.position_beats - before.position_beats).abs() < 1e-9,
            "{before:?} -> {after:?}"
        );
    }

    #[test]
    fn resume_after_pause_queues_continue_byte() {
        let mut engine = playing_engine();
        run_for(&mut engine, 0.5);
        engine.pause();
        engine.advance(BLOCK);
        engine.play();
        let bytes = engine.advance(BLOCK);
        assert_eq!(bytes.first(), Some(&MIDI_CLOCK_CONTINUE), "{bytes:?}");
    }

    #[test]
    fn stop_rewinds_and_next_play_starts_over() {
        let mut engine = playing_engine();
        run_for(&mut engine, 1.0);
        engine.stop();
        let bytes = engine.advance(BLOCK);
        assert_eq!(bytes, vec![MIDI_CLOCK_STOP], "{bytes:?}");
        let snap = engine.snapshot();
        assert_eq!(snap.state, TransportState::Stopped);
        assert_eq!(snap.position_samples, 0);
        assert_eq!(snap.position_beats, 0.0);
        engine.play();
        let bytes = engine.advance(BLOCK);
        assert_eq!(bytes.first(), Some(&MIDI_CLOCK_START), "{bytes:?}");
    }

    #[test]
    fn redundant_commands_queue_no_byte_and_keep_version() {
        let mut engine = ClockEngine::new(120.0, SR);
        // Pause/stop while stopped: nothing queued, version untouched.
        engine.pause();
        engine.stop();
        assert_eq!(engine.snapshot().version, 0);
        assert!(engine.advance(BLOCK).is_empty());
        // Play while playing: no re-start byte, version untouched.
        engine.play();
        engine.advance(BLOCK);
        let version = engine.snapshot().version;
        engine.play();
        assert_eq!(engine.snapshot().version, version);
        let bytes = engine.advance(BLOCK);
        assert!(
            !bytes.contains(&MIDI_CLOCK_START) && !bytes.contains(&MIDI_CLOCK_CONTINUE),
            "{bytes:?}"
        );
    }

    #[test]
    fn tempo_change_queues_no_byte_but_bumps_version() {
        let mut engine = playing_engine();
        engine.advance(BLOCK);
        let version = engine.snapshot().version;
        engine.set_bpm(60.0);
        assert_eq!(engine.snapshot().version, version + 1);
        assert_eq!(engine.snapshot().bpm, 60.0);
        let bytes = engine.advance(BLOCK);
        assert!(
            !bytes.contains(&MIDI_CLOCK_START)
                && !bytes.contains(&MIDI_CLOCK_CONTINUE)
                && !bytes.contains(&MIDI_CLOCK_STOP),
            "{bytes:?}"
        );
        // The new tempo governs the tick rate from here: 10 beats in 10 s.
        let mut ticks = 0;
        let mut fed = 0u64;
        while fed < (SR * 10.0) as u64 {
            ticks += engine
                .advance(BLOCK)
                .iter()
                .filter(|b| **b == MIDI_CLOCK_TICK)
                .count();
            fed += BLOCK;
        }
        assert!(
            (235..=245).contains(&ticks),
            "ticks in 10 s at 60 BPM: {ticks}"
        );
    }

    #[test]
    fn out_of_range_tempos_are_ignored() {
        let mut engine = playing_engine();
        let version = engine.snapshot().version;
        for bpm in [0.0, -120.0, 19.0, 301.0, f64::NAN, f64::INFINITY] {
            engine.set_bpm(bpm);
            assert_eq!(engine.snapshot().bpm, 120.0, "bpm {bpm}");
            assert_eq!(engine.snapshot().version, version, "bpm {bpm}");
        }
    }

    #[test]
    fn time_signature_defaults_to_4_4_and_changes_bump_version_once() {
        let mut engine = ClockEngine::new(120.0, SR);
        let snap = engine.snapshot();
        assert_eq!(snap.time_signature_numerator, 4);
        assert_eq!(snap.time_signature_denominator, 4);
        // Re-setting the current signature is a no-op.
        engine.set_time_signature(4, 4);
        assert_eq!(engine.snapshot().version, 0);
        // A change applies and bumps the version exactly once.
        engine.set_time_signature(3, 4);
        let snap = engine.snapshot();
        assert_eq!(snap.time_signature_numerator, 3);
        assert_eq!(snap.time_signature_denominator, 4);
        assert_eq!(snap.version, 1);
        engine.set_time_signature(3, 4);
        assert_eq!(engine.snapshot().version, 1);
        // Every power-of-two denominator up to 32 is accepted.
        for den in [1, 2, 8, 16, 32] {
            engine.set_time_signature(7, den);
            assert_eq!(engine.snapshot().time_signature_denominator, den);
        }
    }

    #[test]
    fn invalid_time_signatures_are_ignored() {
        let mut engine = playing_engine();
        engine.set_time_signature(6, 8);
        let version = engine.snapshot().version;
        for (num, den) in [(0, 4), (-3, 4), (4, 0), (4, 3), (4, 64), (4, -4)] {
            engine.set_time_signature(num, den);
            let snap = engine.snapshot();
            assert_eq!(snap.time_signature_numerator, 6, "{num}/{den}");
            assert_eq!(snap.time_signature_denominator, 8, "{num}/{den}");
            assert_eq!(snap.version, version, "{num}/{den}");
        }
    }

    #[test]
    fn snapshot_names_match_backing_style() {
        assert_eq!(TransportState::Stopped.as_str(), "Stopped");
        assert_eq!(TransportState::Playing.as_str(), "Playing");
        assert_eq!(TransportState::Paused.as_str(), "Paused");
    }
}
