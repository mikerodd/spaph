//! Persisted default MIDI input and audio output.

use crate::{config, save_config_defaults};
use spaph_types::{Result, SpaphError};

/// The defaults shown by the console and the web API.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Defaults {
    pub midi_input: Option<String>,
    pub audio_output: Option<String>,
}

/// Read the current defaults.
pub fn defaults() -> Defaults {
    let cfg = config().read().unwrap();
    Defaults {
        midi_input: cfg.defaults.midi_input.clone(),
        audio_output: cfg.defaults.audio_output.clone(),
    }
}

/// Update and persist the defaults. The caller applies any live audio-device
/// change first; this only records the new values.
pub fn set_defaults(midi_input: Option<String>, audio_output: Option<String>) -> Result<Defaults> {
    {
        let mut cfg = config().write().unwrap();
        cfg.defaults.midi_input = midi_input;
        cfg.defaults.audio_output = audio_output;
    }
    save_config_defaults().map_err(SpaphError::Config)?;
    Ok(defaults())
}
