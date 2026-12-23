//! Audio device selection helpers and plugin audio connections.

use crate::{AppError, AppResult};

/// One compiled-in audio backend.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioBackendView {
    pub name: String,
    pub available: bool,
    pub in_use: bool,
}

/// Backends plus the startup-only stream settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioSettingsView {
    pub backends: Vec<AudioBackendView>,
    pub sample_rate: u32,
    pub buffer_size: usize,
    pub output: String,
}

/// Pick a device from `names`: a numeric token is an index from `audio list`; any other token
/// must be part of exactly one device name (case-insensitive).
pub fn match_device(token: &str, names: &[String]) -> AppResult<usize> {
    if let Ok(i) = token.parse::<usize>() {
        return Ok(i);
    }
    let needle = token.to_lowercase();
    let hits: Vec<usize> = names
        .iter()
        .enumerate()
        .filter(|(_, n)| n.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect();
    match hits.as_slice() {
        [i] => Ok(*i),
        [] => Err(AppError::invalid(format!(
            "no audio device matches '{}'",
            token
        ))),
        _ => {
            let list: Vec<String> = hits
                .iter()
                .map(|&i| format!("[{}] {}", i, names[i]))
                .collect();
            Err(AppError::invalid(format!(
                "audio device '{}' matches more than one device: {}",
                token,
                list.join(", ")
            )))
        }
    }
}

pub fn resolve_device_arg(token: &str) -> AppResult<usize> {
    if let Ok(i) = token.parse::<usize>() {
        return Ok(i);
    }
    let names = spaph_audio::list_devices()?;
    match_device(token, &names)
}

/// Output devices visible to the current backend.
pub fn audio_outputs() -> AppResult<Vec<String>> {
    Ok(spaph_audio::list_devices()?)
}

/// Audio backends and the startup-only stream settings.
pub fn audio_settings() -> AudioSettingsView {
    AudioSettingsView {
        backends: spaph_audio::backend_list()
            .into_iter()
            .map(|(name, available, in_use)| AudioBackendView {
                name,
                available,
                in_use,
            })
            .collect(),
        sample_rate: spaph_audio::get_sample_rate(),
        buffer_size: spaph_audio::get_buffer_size(),
        output: audio_output_name(),
    }
}

/// Select the live audio output. A name is resolved through [`resolve_device_arg`];
/// `None` selects the backend default. Returns the selected index.
pub fn set_audio_output(token: Option<&str>) -> AppResult<Option<usize>> {
    let idx = match token {
        Some(token) => Some(resolve_device_arg(token)?),
        None => None,
    };
    spaph_audio::set_output_device(idx)?;
    Ok(idx)
}

/// Mix a plugin to the current output device (`audio connect <id>`).
/// Returns the device name shown to the user.
pub fn connect_plugin_to_audio(id: u32) -> AppResult<String> {
    let handles = {
        let mgr = crate::manager().lock().unwrap();
        (
            mgr.get_instance(id),
            mgr.get_midi_queue(id),
            mgr.get_gain_handle(id),
        )
    };
    let dev_idx = spaph_audio::get_device_index();
    let (Some(inst), Some(queue), Some(gain)) = handles else {
        return Err(AppError::not_found(format!("plugin {} not found", id)));
    };
    spaph_audio::set_output_device(dev_idx)?;
    spaph_audio::arm(id, inst, gain, queue)?;
    Ok(match dev_idx {
        Some(i) => spaph_audio::device_name(Some(i)).unwrap_or_else(|| format!("device {}", i)),
        None => "default".to_string(),
    })
}

/// Name of the current audio output, as shown to the user.
pub fn audio_output_name() -> String {
    match spaph_audio::get_device_index() {
        Some(i) => spaph_audio::device_name(Some(i)).unwrap_or_else(|| format!("device {}", i)),
        None => "default".to_string(),
    }
}

/// Stop mixing a plugin to the audio output (`audio disconnect <id>`).
pub fn disconnect_plugin_from_audio(id: u32) -> AppResult<()> {
    if !spaph_audio::active_ids().contains(&id) {
        return Err(AppError::not_found(format!(
            "plugin {} is not connected to audio",
            id
        )));
    }
    Ok(spaph_audio::disarm(id)?)
}
