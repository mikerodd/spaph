//! Lock-free level metering for the audio graph.
//!
//! The audio thread writes one [`Meter`] per active plugin every block; the UI
//! reads a snapshot. All ballistics run in the audio thread, so a slow reader
//! still sees held peaks and a latched clip indicator.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// RMS integration time (VU-like), in seconds.
const RMS_TAU: f32 = 0.3;
/// Peak release rate in dB per second.
const PEAK_DECAY_DB_PER_SEC: f32 = 20.0;
/// How long the clip indicator stays on, in seconds.
const CLIP_HOLD: f32 = 2.0;

/// A snapshot of one plugin's meter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeterReading {
    /// RMS level (linear, 0..).
    pub rms: f32,
    /// Peak level (linear, 0..), with instant attack and slow release.
    pub peak: f32,
    /// True while the clip indicator is latched.
    pub clip: bool,
}

/// Atomics shared by the audio thread and the UI.
pub struct Meter {
    rms: AtomicU32,
    peak: AtomicU32,
    clip: AtomicBool,
    /// Smoothed mean square, kept by the audio thread only.
    mean_square: AtomicU32,
    /// Remaining clip hold time in seconds.
    clip_hold: AtomicU32,
}

impl Default for Meter {
    fn default() -> Self {
        Self::new()
    }
}

impl Meter {
    pub fn new() -> Self {
        Self {
            rms: AtomicU32::new(0),
            peak: AtomicU32::new(0),
            clip: AtomicBool::new(false),
            mean_square: AtomicU32::new(0),
            clip_hold: AtomicU32::new(0),
        }
    }

    /// Current values, safe to call from any thread.
    pub fn reading(&self) -> MeterReading {
        MeterReading {
            rms: f32::from_bits(self.rms.load(Ordering::Relaxed)),
            peak: f32::from_bits(self.peak.load(Ordering::Relaxed)),
            clip: self.clip.load(Ordering::Relaxed),
        }
    }

    /// Feed one processed block. `peak` is the absolute maximum, `mean_square`
    /// the average of the squared samples, `dt` the block duration in seconds,
    /// and `gain` the host gain applied on this path.
    pub fn update(&self, peak: f32, mean_square: f32, dt: f32, gain: f32) {
        if !(dt > 0.0) || !dt.is_finite() {
            return;
        }
        let gain = if gain.is_finite() { gain.max(0.0) } else { 0.0 };
        let mut peak = peak * gain;
        let mut mean_square = mean_square * gain * gain;
        if !peak.is_finite() {
            peak = 0.0;
        }
        if !mean_square.is_finite() {
            mean_square = 0.0;
        }

        // RMS: one-pole smoothing of the mean square.
        let alpha = 1.0 - (-dt / RMS_TAU).exp();
        let prev = f32::from_bits(self.mean_square.load(Ordering::Relaxed));
        let prev = if prev.is_finite() { prev } else { 0.0 };
        let ms = prev + alpha * (mean_square - prev);
        self.mean_square.store(ms.to_bits(), Ordering::Relaxed);
        self.rms
            .store(ms.max(0.0).sqrt().to_bits(), Ordering::Relaxed);

        // Peak: instant attack, exponential release.
        let prev = f32::from_bits(self.peak.load(Ordering::Relaxed));
        let prev = if prev.is_finite() { prev } else { 0.0 };
        let decay = 10f32.powf(-PEAK_DECAY_DB_PER_SEC * dt / 20.0);
        let held = (prev * decay).max(peak);
        self.peak.store(held.to_bits(), Ordering::Relaxed);

        // Clip: latch for CLIP_HOLD seconds after reaching 0 dBFS.
        let mut hold = f32::from_bits(self.clip_hold.load(Ordering::Relaxed));
        if !hold.is_finite() {
            hold = 0.0;
        }
        if peak >= 1.0 {
            hold = CLIP_HOLD;
        } else {
            hold = (hold - dt).max(0.0);
        }
        self.clip_hold.store(hold.to_bits(), Ordering::Relaxed);
        self.clip.store(hold > 0.0, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_converges_towards_the_mean_square() {
        let m = Meter::new();
        // mean square 0.25 → RMS 0.5
        for _ in 0..200 {
            m.update(0.5, 0.25, 0.01, 1.0);
        }
        let r = m.reading();
        assert!((r.rms - 0.5).abs() < 0.01, "{}", r.rms);
    }

    #[test]
    fn gain_scales_levels() {
        let m = Meter::new();
        m.update(0.5, 0.25, 0.01, 0.5);
        let r = m.reading();
        assert!((r.peak - 0.25).abs() < 1e-6, "{}", r.peak);
        assert!(r.rms < 0.5, "{}", r.rms);
    }

    #[test]
    fn peak_holds_then_decays() {
        let m = Meter::new();
        m.update(1.0, 1.0, 0.01, 1.0);
        let first = m.reading().peak;
        assert!(first >= 0.99, "{}", first);
        for _ in 0..100 {
            m.update(0.0, 0.0, 0.01, 1.0);
        }
        let later = m.reading().peak;
        assert!(later < first * 0.5, "{} -> {}", first, later);
    }

    #[test]
    fn clip_latches_for_two_seconds() {
        let m = Meter::new();
        m.update(1.2, 1.0, 0.1, 1.0);
        assert!(m.reading().clip);
        for _ in 0..19 {
            m.update(0.0, 0.0, 0.1, 1.0);
        }
        assert!(m.reading().clip, "still latched after 1.9 s");
        m.update(0.0, 0.0, 0.1, 1.0);
        m.update(0.0, 0.0, 0.1, 1.0);
        assert!(!m.reading().clip, "released after 2 s");
    }

    #[test]
    fn non_finite_input_does_not_poison_the_meter() {
        let m = Meter::new();
        m.update(f32::NAN, f32::NAN, 0.01, 1.0);
        let r = m.reading();
        assert_eq!(r.peak, 0.0);
        assert_eq!(r.rms, 0.0);
        m.update(0.5, 0.25, 0.01, 1.0);
        assert!(m.reading().peak > 0.0);
    }
}
