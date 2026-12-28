//! Transport commands: load/playback control sent to the decoder worker.

use super::engine::run;
use super::*;

/// Load `name` (relative to the backing folder), replacing any track already loaded. Decoding
/// errors are returned here, before the previous track is dropped.
pub fn load(name: &str) -> Result<()> {
    let dir = DIR
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| SpaphError::Audio("backing_dir is not set in the config".into()))?;
    let path = resolve(&dir, name)?;
    let rate = shared().out_rate.load(Relaxed);
    let source = decode::open(&path, rate)?;
    let duration_secs = source.duration_secs().filter(|d| d.is_finite() && *d > 0.0);

    unload();
    let s = shared();
    *s.file.lock().unwrap() = Some(name.trim().trim_matches('"').to_string());
    *s.duration_secs.lock().unwrap() = duration_secs;
    let (tx, rx) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("backing-decoder".into())
        .spawn(move || run(source, rx))
        .map_err(|e| SpaphError::Audio(format!("cannot start decoder thread: {e}")))?;
    *WORKER.lock().unwrap() = Some(Worker { tx, handle });
    Ok(())
}

/// Stop and forget the loaded track.
pub fn unload() {
    let worker = WORKER.lock().unwrap().take();
    if let Some(Worker { tx, handle }) = worker {
        drop(tx);
        let _ = handle.join();
    }
    let s = shared();
    s.state.store(State::Stopped as u8, Relaxed);
    s.buffer.lock().unwrap().clear();
    s.position.store(0, Relaxed);
    s.end_of_stream.store(false, Relaxed);
    *s.file.lock().unwrap() = None;
    *s.duration_secs.lock().unwrap() = None;
}

fn send(cmd: Command) -> Result<()> {
    let guard = WORKER.lock().unwrap();
    let worker = guard
        .as_ref()
        .ok_or_else(|| SpaphError::Audio("no backing track loaded".into()))?;
    worker
        .tx
        .send(cmd)
        .map_err(|_| SpaphError::Audio("backing decoder stopped".into()))
}

fn require_loaded() -> Result<()> {
    if shared().file.lock().unwrap().is_none() {
        return Err(SpaphError::Audio("no backing track loaded".into()));
    }
    Ok(())
}

/// Start playback. After the end of the file, starts again from the beginning.
pub fn play() -> Result<()> {
    require_loaded()?;
    let s = shared();
    if s.end_of_stream.load(Relaxed) && s.buffer.lock().unwrap().is_empty() {
        send(Command::Seek(0.0))?;
    }
    // Wait for a little decoded audio before starting the callback clock:
    // starting into an empty buffer makes the first blocks run dry (clicks).
    let rate = s.out_rate.load(Relaxed) as usize;
    let want = rate / 2 * 2; // 0.5s of stereo samples
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if s.end_of_stream.load(Relaxed) || s.buffer.lock().unwrap().len() >= want {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    s.state.store(State::Playing as u8, Relaxed);
    Ok(())
}

/// Pause in place. Does nothing when not playing.
pub fn pause() {
    let s = shared();
    let _ = s
        .state
        .compare_exchange(State::Playing as u8, State::Paused as u8, Relaxed, Relaxed);
}

/// Stop and return to the beginning.
pub fn stop() -> Result<()> {
    require_loaded()?;
    shared().state.store(State::Stopped as u8, Relaxed);
    send(Command::Seek(0.0))
}

/// Jump to the beginning, keeping the current state.
pub fn begin() -> Result<()> {
    require_loaded()?;
    send(Command::Seek(0.0))
}

/// Move to `secs` from the start of the file, clamped to the loaded track.
pub fn seek_to(secs: f64) -> Result<()> {
    require_loaded()?;
    let target = secs.max(0.0);
    let target = match *shared().duration_secs.lock().unwrap() {
        Some(d) => target.min(d),
        None => target,
    };
    send(Command::Seek(target))
}

/// Move by `delta` seconds from the current position (negative goes back).
pub fn seek_relative(delta: f64) -> Result<()> {
    require_loaded()?;
    let s = shared();
    let rate = s.out_rate.load(Relaxed) as f64;
    let current = s.position.load(Relaxed) as f64 / rate;
    send(Command::Seek((current + delta).max(0.0)))
}

/// Set the volume in dB, clamped to the supported range. Returns the level that was set.
pub fn set_volume_db(db: f32) -> f32 {
    let db = clamp_db(db);
    let s = shared();
    s.gain.store(db_to_gain(db).to_bits(), Relaxed);
    *s.volume_db.lock().unwrap() = db;
    db
}

/// Change the volume by `delta` dB.
pub fn change_volume_db(delta: f32) -> f32 {
    let current = *shared().volume_db.lock().unwrap();
    set_volume_db(current + delta)
}

pub fn status() -> Status {
    let s = shared();
    // Surface realtime hazards (buffer-lock misses / underruns) here, off the audio thread.
    let misses = s.lock_misses.load(Relaxed);
    let underruns = s.underruns.load(Relaxed);
    let slow = s.slow_chunks.load(Relaxed);
    {
        let mut logged = s.diag_logged.lock().unwrap();
        if misses > logged.0 || underruns > logged.1 || slow > logged.2 {
            let last = s.last_underrun.lock().unwrap().clone();
            tracing::warn!(
                "backing: {} buffer-lock miss(es), {} underrun(s) so far (last: {}, slow chunks: {}, max chunk {}ms)",
                misses,
                underruns,
                last.as_deref().unwrap_or("-"),
                slow,
                s.max_chunk_us.load(Relaxed) / 1000,
            );
            *logged = (misses, underruns, slow);
        }
    }
    let rate = s.out_rate.load(Relaxed) as f64;
    Status {
        file: s.file.lock().unwrap().clone(),
        state: State::from_u8(s.state.load(Relaxed)),
        position_secs: s.position.load(Relaxed) as f64 / rate,
        duration_secs: *s.duration_secs.lock().unwrap(),
        volume_db: *s.volume_db.lock().unwrap(),
    }
}
