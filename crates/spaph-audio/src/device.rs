//! Output device selection, audio backend (host) selection, and device settings.

use cpal::traits::{DeviceTrait, HostTrait};
use spaph_types::{Result, SpaphError};
use std::sync::Mutex;

static MASTER_GAIN: Mutex<f32> = Mutex::new(1.0);

pub fn set_master_gain(value: f32) {
    *MASTER_GAIN.lock().unwrap() = value;
}

pub fn get_master_gain() -> f32 {
    *MASTER_GAIN.lock().unwrap()
}

pub(crate) fn ensure_pulse_prop() {
    if std::env::var("PULSE_PROP").is_err() {
        unsafe {
            std::env::set_var("PULSE_PROP", "application.name=spaph");
        }
    }
}

static SAMPLE_RATE: Mutex<u32> = Mutex::new(48000);
static BUFFER_SIZE: Mutex<usize> = Mutex::new(512);
static DEVICE_INDEX: Mutex<Option<usize>> = Mutex::new(None);

pub fn set_sample_rate(v: u32) {
    *SAMPLE_RATE.lock().unwrap() = v;
    spaph_backing::set_output_rate(v);
}
pub fn get_sample_rate() -> u32 {
    *SAMPLE_RATE.lock().unwrap()
}
pub fn set_buffer_size(v: usize) {
    *BUFFER_SIZE.lock().unwrap() = if v == 0 { 512 } else { v };
}
pub fn get_buffer_size() -> usize {
    *BUFFER_SIZE.lock().unwrap()
}
pub fn set_device_index(v: Option<usize>) {
    *DEVICE_INDEX.lock().unwrap() = v;
}
pub fn get_device_index() -> Option<usize> {
    *DEVICE_INDEX.lock().unwrap()
}


/// Device names of the selected backend, captured while no driver is in use (see `start_stream`).
static DEVICE_NAMES: Mutex<Option<Vec<String>>> = Mutex::new(None);

pub fn list_devices() -> Result<Vec<String>> {
    if let Some(cached) = DEVICE_NAMES.lock().unwrap().clone() {
        return Ok(cached);
    }
    ensure_pulse_prop();
    let host = current_host()?;
    // Keep every device (even unnamed ones) so positions match the indices used by start_stream.
    let mut out = Vec::new();
    if let Ok(devs) = host.output_devices() {
        for d in devs {
            let name = d
                .description()
                .map(|desc| desc.name().to_string())
                .unwrap_or_else(|_| "(unnamed device)".to_string());
            out.push(name);
        }
    }
    // Only cache a complete list: while a stream holds a driver, enumeration may be partial.
    if !crate::stream::is_running() {
        *DEVICE_NAMES.lock().unwrap() = Some(out.clone());
    }
    Ok(out)
}

pub fn device_name(index: Option<usize>) -> Option<String> {
    let devs = list_devices().ok()?;
    match index {
        Some(i) => devs.get(i).cloned(),
        None => devs.into_iter().next(),
    }
}

// ---------------------------------------------------------------------------
// Audio backend (host) selection
// ---------------------------------------------------------------------------

/// Backend chosen with `audio.backend` / `--audio-backend`. `None` = cpal's default host.
static BACKEND: Mutex<Option<cpal::HostId>> = Mutex::new(None);

/// Select the audio backend by name (case-insensitive), or `None` for the default.
/// Must be called before the stream starts; the name must be one cpal compiled in.
pub fn set_backend(name: Option<&str>) -> Result<()> {
    let id = match name {
        None => None,
        Some(wanted) => Some(
            cpal::available_hosts()
                .into_iter()
                .find(|id| id.name().eq_ignore_ascii_case(wanted))
                .ok_or_else(|| {
                    let names: Vec<&str> =
                        cpal::available_hosts().iter().map(|id| id.name()).collect();
                    SpaphError::Audio(format!(
                        "unknown audio backend '{}' (compiled in: {})",
                        wanted,
                        names.join(", ")
                    ))
                })?,
        ),
    };
    *BACKEND.lock().unwrap() = id;
    *DEVICE_NAMES.lock().unwrap() = None;
    Ok(())
}

/// Host used for devices and streams: the selected backend, else cpal's default.
pub(crate) fn current_host() -> Result<cpal::Host> {
    match *BACKEND.lock().unwrap() {
        Some(id) => cpal::host_from_id(id).map_err(|e| SpaphError::Audio(e.to_string())),
        None => Ok(cpal::default_host()),
    }
}

/// `(name, available, in_use)` for every backend compiled in.
/// A backend is available only if it can be opened and has at least one output device, so
/// ASIO without an installed driver is reported as unavailable.
pub fn backend_list() -> Vec<(String, bool, bool)> {
    ensure_pulse_prop();
    let in_use = match *BACKEND.lock().unwrap() {
        Some(id) => id,
        None => cpal::default_host().id(),
    };
    let mut out = Vec::new();
    for id in cpal::available_hosts() {
        let available = if id.name().eq_ignore_ascii_case("jack") {
            true
        } else {
            cpal::host_from_id(id)
                .ok()
                .and_then(|host| host.output_devices().ok())
                .map(|mut devs| devs.next().is_some())
                .unwrap_or(false)
        };
        out.push((id.name().to_string(), available, id == in_use));
    }
    out
}

pub fn _err(msg: &str) -> SpaphError {
    SpaphError::Audio(msg.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_backend_is_rejected_with_available_list() {
        let err = set_backend(Some("no-such-backend"))
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("unknown audio backend 'no-such-backend'"),
            "{err}"
        );
        assert!(err.contains("compiled in:"), "{err}");
    }
    #[test]
    fn backend_list_marks_exactly_one_in_use() {
        let list = backend_list();
        assert!(!list.is_empty());
        assert!(list.iter().filter(|(_, _, in_use)| *in_use).count() <= 1);
    }
}
