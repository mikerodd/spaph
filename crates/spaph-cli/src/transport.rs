//! `transport` host transport commands.

use crate::*;

const USAGE: &str = "usage: transport [play | pause | stop | bpm <bpm> | time <n>/<d>]";

/// Parse a `<numerator>/<denominator>` time signature (`3/4`, `6/8`, ...).
fn parse_time_signature(text: &str) -> Result<(i32, i32), CommandError> {
    let invalid = || {
        CommandError::from(spaph_app::AppError::invalid(format!(
            "transport time: expected <numerator>/<denominator>: {text}"
        )))
    };
    let (num, den) = text.split_once('/').ok_or_else(invalid)?;
    Ok((
        num.parse().map_err(|_| invalid())?,
        den.parse().map_err(|_| invalid())?,
    ))
}

/// `transport` commands: the host transport every plugin follows.
///
/// `transport` alone shows the state; `play` starts or resumes, `pause`
/// halts in place, `stop` halts and rewinds, `bpm <bpm>` sets the tempo,
/// and `time <n>/<d>` sets the time signature. Plugins receive the
/// transport as VST3 context (playing, tempo, time signature, position)
/// and as MIDI clock bytes (Start/Continue/Stop, 24 ppqn ticks).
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
        Some("time") if parts.len() == 3 => {
            let (numerator, denominator) = parse_time_signature(&parts[2])?;
            spaph_app::transport_set_time_signature(numerator, denominator)
        }
        _ => return Err(CommandError::failed(USAGE.to_string())),
    }
    .map_err(CommandError::from)?;
    Ok(vec![format!(
        "transport: {} | {} bpm | {}/{} | beat {:.3}",
        view.state,
        view.bpm,
        view.time_signature_numerator,
        view.time_signature_denominator,
        view.position_beats
    )]
    .to_output())
}
