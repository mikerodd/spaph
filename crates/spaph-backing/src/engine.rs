//! Decoder worker loop and audio-thread mixing.

use super::*;
use std::sync::atomic::Ordering::*;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

pub fn mix_into(out: &mut [f32], channels: usize) -> MixStats {
    let s = shared();
    if channels == 0 || State::from_u8(s.state.load(Relaxed)) != State::Playing {
        return MixStats::default();
    }
    // The decoder holds the buffer lock only briefly (one extend); spin a few
    // times before giving up and skipping the block (which would click).
    let mut buffer = match s.buffer.try_lock() {
        Ok(b) => b,
        Err(_) => {
            let mut locked = None;
            for _ in 0..64 {
                std::hint::spin_loop();
                if let Ok(b) = s.buffer.try_lock() {
                    locked = Some(b);
                    break;
                }
            }
            match locked {
                Some(b) => b,
                None => {
                    s.lock_misses.fetch_add(1, Relaxed);
                    return MixStats::default();
                }
            }
        }
    };
    let gain = f32::from_bits(s.gain.load(Relaxed));
    let frames = out.len() / channels;
    let available = buffer.len() / 2;
    let (played, stats) = mix_block(&mut buffer, out, channels, gain);
    if played < frames && !s.end_of_stream.load(Relaxed) {
        s.underruns.fetch_add(1, Relaxed);
        let rate = s.out_rate.load(Relaxed).max(1) as f64;
        let pos = s.position.load(Relaxed) as f64 / rate;
        *s.last_underrun.lock().unwrap() = Some(format!(
            "pos {pos:.2}s, buffer had {available} frames, played {played}/{frames}"
        ));
    }
    s.position.fetch_add(played as u64, Relaxed);
    if played < frames && s.end_of_stream.load(Relaxed) && buffer.is_empty() {
        s.state.store(State::Stopped as u8, Relaxed);
    }
    stats
}

/// Mix as many stereo frames from `buffer` as fit in `out`.
/// Returns the number of frames used and the level statistics of the samples added.
pub fn mix_block(
    buffer: &mut VecDeque<f32>,
    out: &mut [f32],
    channels: usize,
    gain: f32,
) -> (usize, MixStats) {
    let frames = out.len() / channels;
    let mut used = 0;
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    let mut count = 0usize;
    while used < frames && buffer.len() >= 2 {
        let left = buffer.pop_front().unwrap_or(0.0) * gain;
        let right = buffer.pop_front().unwrap_or(0.0) * gain;
        let base = used * channels;
        if channels == 1 {
            let v = 0.5 * (left + right);
            out[base] += v;
            peak = peak.max(v.abs());
            sum_sq += (v as f64) * (v as f64);
            count += 1;
        } else {
            out[base] += left;
            out[base + 1] += right;
            peak = peak.max(left.abs()).max(right.abs());
            sum_sq += (left as f64) * (left as f64) + (right as f64) * (right as f64);
            count += 2;
        }
        used += 1;
    }
    let mean_square = if count > 0 {
        (sum_sq / count as f64) as f32
    } else {
        0.0
    };
    (used, MixStats { peak, mean_square })
}

/// Decoder thread: keeps the buffer filled and applies seek requests.
pub(super) fn run(mut source: super::decode::Source, rx: Receiver<Command>) {
    let s = shared();
    let target = (BUFFER_SECONDS * s.out_rate.load(Relaxed) as f32) as usize * 2;
    loop {
        loop {
            match rx.try_recv() {
                Ok(Command::Seek(secs)) => match source.seek(secs) {
                    Ok(()) => {
                        let mut buffer = s.buffer.lock().unwrap();
                        buffer.clear();
                        let rate = s.out_rate.load(Relaxed) as f64;
                        s.position.store((secs * rate) as u64, Relaxed);
                        s.end_of_stream.store(false, Relaxed);
                    }
                    Err(e) => tracing::error!("backing seek failed: {e}"),
                },
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let full = s.buffer.lock().unwrap().len() >= target;
        if s.end_of_stream.load(Relaxed) || full {
            thread::sleep(Duration::from_millis(5));
            continue;
        }
        let t = Instant::now();
        let chunk = source.next_chunk();
        let us = t.elapsed().as_micros() as u64;
        s.max_chunk_us.fetch_max(us, Relaxed);
        if us > 50_000 {
            s.slow_chunks.fetch_add(1, Relaxed);
        }
        match chunk {
            Ok(Some(samples)) => s.buffer.lock().unwrap().extend(samples),
            Ok(None) => s.end_of_stream.store(true, Relaxed),
            Err(e) => {
                tracing::error!("backing decode failed: {e}");
                s.end_of_stream.store(true, Relaxed);
            }
        }
    }
}
