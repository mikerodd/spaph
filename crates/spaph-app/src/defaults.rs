//! Persisted default audio output.

use crate::{AppResult, config, save_config_defaults};

/// The defaults shown by the console and the web API.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Defaults {
    pub audio_output: Option<String>,
}

/// Port of the VNC server running on this host, proxied loopback-only by
/// the Engines web view.
pub fn vnc_port() -> u16 {
    config()
        .read()
        .map(|cfg| spaph_config::vnc_port(&cfg))
        .unwrap_or(spaph_config::DEFAULT_VNC_PORT)
}

/// Read the current defaults.
pub fn defaults() -> Defaults {
    let cfg = config().read().unwrap();
    Defaults {
        audio_output: cfg.defaults.audio_output.clone(),
    }
}

/// Update and persist the defaults. The caller applies any live audio-device
/// change first; this only records the new values.
pub fn set_defaults(audio_output: Option<String>) -> AppResult<Defaults> {
    {
        let mut cfg = config().write().unwrap();
        cfg.defaults.audio_output = audio_output;
    }
    save_config_defaults()?;
    Ok(defaults())
}
