//! Backing-track player for spaph.
//!
//! A stereo file is decoded on a worker thread, resampled to the stream rate and queued in a
//! buffer. The audio callback mixes that buffer into the output with [`mix_into`], so it never
//! decodes or touches the disk. Only one track is loaded at a time.

mod decode;
mod engine;
mod transport;

pub use engine::{mix_block, mix_into};
pub use transport::{
    begin, change_volume_db, load, pause, play, seek_relative, seek_to, set_volume_db, status,
    stop, unload,
};

#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use spaph_types::{Result, SpaphError};

pub const DEFAULT_VOLUME_DB: f32 = 0.0;
pub const VOLUME_MIN_DB: f32 = -60.0;
pub const VOLUME_MAX_DB: f32 = 6.0;
/// Amount `backing volume +` / `-` changes the level by, in dB.
pub const VOLUME_STEP_DB: f32 = 2.0;
/// How far ahead of playback the decoder keeps the buffer filled.
const BUFFER_SECONDS: f32 = 5.0;
const DEFAULT_OUT_RATE: u32 = 48000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Playing,
    Paused,
}

impl State {
    fn from_u8(v: u8) -> State {
        match v {
            1 => State::Playing,
            2 => State::Paused,
            _ => State::Stopped,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub file: Option<String>,
    pub state: State,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub volume_db: f32,
}

/// A playable file found in the backing folder.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackFile {
    /// Name relative to the backing folder (`/`-separated, subfolders included).
    pub file: String,
    pub duration_secs: Option<f64>,
}

struct Shared {
    state: AtomicU8,
    /// Interleaved stereo at the output rate, waiting to be mixed.
    buffer: Mutex<VecDeque<f32>>,
    /// Frames already played since the start of the file.
    position: AtomicU64,
    /// The decoder has queued the whole file.
    end_of_stream: AtomicBool,
    /// Linear gain of the current volume setting (f32 bits).
    gain: AtomicU32,
    volume_db: Mutex<f32>,
    out_rate: AtomicU32,
    file: Mutex<Option<String>>,
    duration_secs: Mutex<Option<f64>>,
    /// Audio-callback buffer-lock misses (whole block skipped).
    lock_misses: AtomicU64,
    /// Blocks where decoded audio ran dry mid-track (silence inserted).
    underruns: AtomicU64,
    /// Worker chunks that took >50ms to produce (each is ~46ms of audio).
    slow_chunks: AtomicU64,
    max_chunk_us: AtomicU64,
    /// Human-readable detail of the most recent underrun.
    last_underrun: Mutex<Option<String>>,
    /// Last counter values reported by `status()`.
    diag_logged: Mutex<(u64, u64, u64)>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn shared() -> &'static Shared {
    SHARED.get_or_init(|| Shared {
        state: AtomicU8::new(State::Stopped as u8),
        buffer: Mutex::new(VecDeque::new()),
        position: AtomicU64::new(0),
        end_of_stream: AtomicBool::new(false),
        gain: AtomicU32::new(db_to_gain(DEFAULT_VOLUME_DB).to_bits()),
        volume_db: Mutex::new(DEFAULT_VOLUME_DB),
        out_rate: AtomicU32::new(DEFAULT_OUT_RATE),
        file: Mutex::new(None),
        duration_secs: Mutex::new(None),
        lock_misses: AtomicU64::new(0),
        underruns: AtomicU64::new(0),
        slow_chunks: AtomicU64::new(0),
        max_chunk_us: AtomicU64::new(0),
        last_underrun: Mutex::new(None),
        diag_logged: Mutex::new((0, 0, 0)),
    })
}

enum Command {
    /// Move to this many seconds from the start of the file.
    Seek(f64),
}

struct Worker {
    tx: Sender<Command>,
    handle: JoinHandle<()>,
}

/// Folder that backing file names are resolved in (from `backing_dir` in the config).
pub fn set_backing_dir(dir: Option<PathBuf>) {
    *DIR.lock().unwrap() = dir;
}

/// The configured backing folder, if any.
pub fn backing_dir() -> Option<PathBuf> {
    DIR.lock().unwrap().clone()
}

/// Whether `name` resolves to an existing file inside the backing folder.
pub fn track_exists(name: &str) -> bool {
    let Some(dir) = backing_dir() else {
        return false;
    };
    resolve(&dir, name).map(|p| p.is_file()).unwrap_or(false)
}

/// Every playable file (FLAC/WAV/MP3) under the backing folder, sorted by name.
/// Durations are probed from file headers; files that fail to probe are listed
/// with `duration_secs: None`.
pub fn list_tracks() -> Vec<TrackFile> {
    let Some(dir) = backing_dir() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![dir.clone()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "flac" | "wav" | "mp3"))
            {
                let rel = path
                    .strip_prefix(&dir)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                let duration_secs = decode::probe_duration(&path).ok().flatten();
                out.push(TrackFile {
                    file: rel,
                    duration_secs,
                });
            }
        }
    }
    out.sort_by_key(|t| t.file.to_lowercase());
    out
}

/// Sample rate of the output stream. Tracks at another rate are resampled to it.
pub fn set_output_rate(rate: u32) {
    shared().out_rate.store(rate, Relaxed);
}

pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn clamp_db(db: f32) -> f32 {
    db.clamp(VOLUME_MIN_DB, VOLUME_MAX_DB)
}

/// Resolve `name` inside `dir`. Only plain relative names are accepted, so a track cannot
/// reach outside the backing folder.
pub fn resolve(dir: &Path, name: &str) -> Result<PathBuf> {
    let name = name.trim().trim_matches('"');
    let rel = Path::new(name);
    let plain = !name.is_empty()
        && !name.contains(['\0', ':'])
        && !rel.is_absolute()
        && rel.components().all(|c| matches!(c, Component::Normal(_)));
    if !plain {
        return Err(SpaphError::Audio(format!(
            "invalid backing file name: {name:?}"
        )));
    }
    Ok(dir.join(rel))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MixStats {
    pub peak: f32,
    pub mean_square: f32,
}
