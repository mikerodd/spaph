//! Backing-track use cases shared by the console and web adapters.

use crate::AppResult;

/// Snapshot of the backing player, as presented by the adapters.
#[derive(Clone, Debug, PartialEq)]
pub struct BackingStatusView {
    pub file: Option<String>,
    /// `Stopped`, `Playing` or `Paused`.
    pub state: String,
    pub position_secs: f64,
    pub duration_secs: Option<f64>,
    pub volume_db: f32,
    pub dir_configured: bool,
}

/// A playable file found in the backing folder.
#[derive(Clone, Debug, PartialEq)]
pub struct BackingTrackView {
    pub file: String,
    pub duration_secs: Option<f64>,
}

fn view(status: spaph_backing::Status) -> BackingStatusView {
    BackingStatusView {
        file: status.file,
        state: match status.state {
            spaph_backing::State::Playing => "Playing",
            spaph_backing::State::Paused => "Paused",
            spaph_backing::State::Stopped => "Stopped",
        }
        .to_string(),
        position_secs: status.position_secs,
        duration_secs: status.duration_secs,
        volume_db: status.volume_db,
        dir_configured: spaph_backing::backing_dir().is_some(),
    }
}

pub fn backing_status() -> BackingStatusView {
    view(spaph_backing::status())
}

/// Current backing-track level-meter reading (same ballistics as plugin meters).
pub fn backing_meter() -> crate::MeterView {
    let m = spaph_audio::backing_meter_reading();
    crate::MeterView {
        id: 0,
        rms: m.rms,
        peak: m.peak,
        clip: m.clip,
    }
}

pub fn backing_tracks() -> Vec<BackingTrackView> {
    spaph_backing::list_tracks()
        .into_iter()
        .map(|t| BackingTrackView {
            file: t.file,
            duration_secs: t.duration_secs,
        })
        .collect()
}

pub fn backing_track_exists(name: &str) -> bool {
    spaph_backing::track_exists(name)
}

pub fn backing_load(name: &str) -> AppResult<BackingStatusView> {
    spaph_backing::load(name)?;
    Ok(backing_status())
}

pub fn backing_play() -> AppResult<BackingStatusView> {
    spaph_backing::play()?;
    Ok(backing_status())
}

pub fn backing_pause() -> AppResult<BackingStatusView> {
    spaph_backing::pause();
    Ok(backing_status())
}

pub fn backing_stop() -> AppResult<BackingStatusView> {
    spaph_backing::stop()?;
    Ok(backing_status())
}

pub fn backing_begin() -> AppResult<BackingStatusView> {
    spaph_backing::begin()?;
    Ok(backing_status())
}

pub fn backing_unload() -> AppResult<BackingStatusView> {
    spaph_backing::unload();
    Ok(backing_status())
}

pub fn backing_seek_to(secs: f64) -> AppResult<BackingStatusView> {
    spaph_backing::seek_to(secs)?;
    Ok(backing_status())
}

pub fn backing_seek_relative(delta: f64) -> AppResult<BackingStatusView> {
    spaph_backing::seek_relative(delta)?;
    Ok(backing_status())
}

pub fn backing_set_gain(db: f32) -> AppResult<BackingStatusView> {
    spaph_backing::set_volume_db(db);
    Ok(backing_status())
}
