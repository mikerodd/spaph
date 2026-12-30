//! `transport` host transport commands.

use crate::*;

const USAGE: &str = "usage: transport [play | pause | stop | bpm <bpm>]";

/// `transport` commands: the host transport every plugin follows.
///
/// `transport` alone shows the state; `play` starts or resumes, `pause`
/// halts in place, `stop` halts and rewinds, and `bpm <bpm>` sets the
/// tempo. Plugins receive the transport as VST3 context (playing, tempo,
/// position) and as MIDI clock bytes (Start/Continue/Stop, 24 ppqn ticks).
pub(crate) fn run_transport(parts: &[String]) -> CommandResult {
    let view = match parts.get(1).map(String::as_str) {
        None => Ok(spaph_app::transport_status()),
        Some("play") if parts.len() == 2 => spaph_app::transport_play(),
        Some("pause") if parts.len() == 2 => spaph_app::transport_pause(),
        Some("stop") if parts.len() == 2 => spaph_app::transport_stop(),
        Some("bpm") if parts.len() == 3 => match parts[2].parse::<f64>() {
            Ok(bpm) => spaph_app::transport_set_bpm(bpm),
            Err(_) => Err(spaph_app::AppError::invalid(format!(
                "transport bpm: not a number: {}",
                parts[2]
            ))),
        },
        _ => return Err(CommandError::failed(USAGE.to_string())),
    }
    .map_err(CommandError::from)?;
    Ok(vec![format!(
        "transport: {} | {} bpm | beat {:.3}",
        view.state, view.bpm, view.position_beats
    )]
    .to_output())
}
