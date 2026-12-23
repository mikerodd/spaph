//! `backing` audio file commands.

use crate::*;

/// `backing` commands: play a stereo file from `backing_dir` alongside the plugins.
///
/// `backing load <name>`, `play`, `pause`, `stop`, `begin`, `unload`, `seek <seconds>`,
/// `gain <dB>` (absolute), and `backing` alone for status.
pub(crate) fn backing_command(parts: &[String]) -> CommandResult {
    use spaph_types::SpaphError;
    let name = || parts[2..].join(" ");
    let result: spaph_types::Result<Vec<String>> = match parts.get(1).map(String::as_str) {
        None => {
            let st = spaph_backing::status();
            Ok(vec![format!(
                "backing: {} | {:?} | {:.1} s | {:+.1} dB",
                st.file.as_deref().unwrap_or("(none)"),
                st.state,
                st.position_secs,
                st.volume_db
            )])
        }
        Some("load") if parts.len() >= 3 => spaph_backing::load(&name()).map(|()| Vec::new()),
        Some("unload") => {
            spaph_backing::unload();
            Ok(Vec::new())
        }
        Some("play") => spaph_backing::play().map(|()| Vec::new()),
        Some("pause") => {
            spaph_backing::pause();
            Ok(Vec::new())
        }
        Some("stop") => spaph_backing::stop().map(|()| Vec::new()),
        Some("begin") => spaph_backing::begin().map(|()| Vec::new()),
        Some("seek") if parts.len() == 3 => match parts[2].parse::<f64>() {
            Ok(secs) => spaph_backing::seek_relative(secs).map(|()| Vec::new()),
            Err(_) => Err(SpaphError::Audio(format!("seek: not a number: {}", parts[2]))),
        },
        Some("gain") if parts.len() == 3 => match parts[2].parse::<f32>() {
            Ok(db) => {
                spaph_backing::set_volume_db(db);
                Ok(Vec::new())
            }
            Err(_) => Err(SpaphError::Audio(format!("gain: not a number: {}", parts[2]))),
        },
        _ => Err(SpaphError::Audio(
            "usage: backing [load <name> | play | pause | stop | begin | unload | seek <s> | gain <dB>]".into(),
        )),
    };
    result
        .map_err(|e| CommandError::failed(format!("backing: {}", e)))
        .to_output()
}
