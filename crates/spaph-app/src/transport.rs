//! Host transport use cases shared by the console and web adapters.
//!
//! The tempo engine itself lives in `spaph-audio` (the audio callback
//! advances it per block and applies it to the plugins); these functions
//! are the control surface every adapter calls.

use crate::{AppError, AppResult};

/// Snapshot of the host transport, as presented by the adapters.
#[derive(Clone, Debug, PartialEq)]
pub struct TransportStatusView {
    /// `Stopped`, `Playing` or `Paused`.
    pub state: String,
    pub bpm: f64,
    pub time_signature_numerator: i32,
    pub time_signature_denominator: i32,
    pub position_beats: f64,
    pub position_samples: u64,
}

fn view(snapshot: spaph_audio::TransportSnapshot) -> TransportStatusView {
    TransportStatusView {
        state: snapshot.state.as_str().to_string(),
        bpm: snapshot.bpm,
        time_signature_numerator: snapshot.time_signature_numerator,
        time_signature_denominator: snapshot.time_signature_denominator,
        position_beats: snapshot.position_beats,
        position_samples: snapshot.position_samples,
    }
}

pub fn transport_status() -> TransportStatusView {
    view(spaph_audio::transport_snapshot())
}

/// Start or resume the host transport (plugins see playing transport plus
/// MIDI Start/Continue and clock ticks).
pub fn transport_play() -> AppResult<TransportStatusView> {
    Ok(view(spaph_audio::transport_play()))
}

/// Pause the host transport, retaining the position.
pub fn transport_pause() -> AppResult<TransportStatusView> {
    Ok(view(spaph_audio::transport_pause()))
}

/// Stop the host transport and rewind to the beginning.
pub fn transport_stop() -> AppResult<TransportStatusView> {
    Ok(view(spaph_audio::transport_stop()))
}

/// Set the transport tempo. The accepted range is
/// [`spaph_audio::TRANSPORT_BPM_MIN`]..=[`spaph_audio::TRANSPORT_BPM_MAX`].
pub fn transport_set_bpm(bpm: f64) -> AppResult<TransportStatusView> {
    let (min, max) = (
        spaph_audio::TRANSPORT_BPM_MIN,
        spaph_audio::TRANSPORT_BPM_MAX,
    );
    if !bpm.is_finite() || !(min..=max).contains(&bpm) {
        return Err(AppError::invalid(format!(
            "bpm must be between {min} and {max}, got {bpm}"
        )));
    }
    Ok(view(spaph_audio::transport_set_bpm(bpm)))
}

/// Set the transport time signature. The numerator must be positive and the
/// denominator one of 1, 2, 4, 8, 16 or 32 (the VST3 set).
pub fn transport_set_time_signature(
    numerator: i32,
    denominator: i32,
) -> AppResult<TransportStatusView> {
    if numerator <= 0 {
        return Err(AppError::invalid(format!(
            "time signature numerator must be positive, got {numerator}"
        )));
    }
    if !spaph_audio::is_valid_time_denominator(denominator) {
        return Err(AppError::invalid(format!(
            "time signature denominator must be one of 1, 2, 4, 8, 16, 32, got {denominator}"
        )));
    }
    Ok(view(spaph_audio::transport_set_time_signature(
        numerator,
        denominator,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The transport is process-global, so these tests run one at a time.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn bpm_out_of_range_is_rejected() {
        let _serial = SERIAL.lock().unwrap();
        for bpm in [0.0, -1.0, 19.0, 301.0, f64::NAN, f64::INFINITY] {
            let err = transport_set_bpm(bpm).expect_err("bpm must be rejected");
            assert!(matches!(err, AppError::Invalid(_)), "bpm {bpm}: {err:?}");
            assert!(
                err.to_string().contains("bpm must be between"),
                "bpm {bpm}: {err}"
            );
        }
    }

    #[test]
    fn bpm_in_range_is_applied_and_reported() {
        let _serial = SERIAL.lock().unwrap();
        let view = transport_set_bpm(140.0).expect("140 BPM is in range");
        assert_eq!(view.bpm, 140.0);
        assert_eq!(transport_status().bpm, 140.0);
        assert_eq!(view.state, transport_status().state);
        // Restore the default for other tests.
        transport_set_bpm(spaph_audio::TRANSPORT_BPM_DEFAULT).unwrap();
    }

    #[test]
    fn time_signature_validated_and_reported() {
        let _serial = SERIAL.lock().unwrap();
        for (num, den) in [(0, 4), (-3, 4), (4, 0), (4, 3), (4, 64)] {
            let err =
                transport_set_time_signature(num, den).expect_err("signature must be rejected");
            assert!(matches!(err, AppError::Invalid(_)), "{num}/{den}: {err:?}");
            assert!(
                err.to_string().contains("time signature"),
                "{num}/{den}: {err}"
            );
        }
        let view = transport_set_time_signature(3, 4).expect("3/4 is valid");
        assert_eq!(view.time_signature_numerator, 3);
        assert_eq!(view.time_signature_denominator, 4);
        let status = transport_status();
        assert_eq!(status.time_signature_numerator, 3);
        assert_eq!(status.time_signature_denominator, 4);
        // Restore the default for other tests.
        transport_set_time_signature(
            spaph_audio::TRANSPORT_TIME_NUMERATOR_DEFAULT,
            spaph_audio::TRANSPORT_TIME_DENOMINATOR_DEFAULT,
        )
        .unwrap();
    }

    #[test]
    fn pause_and_stop_report_stopped_family_states() {
        let _serial = SERIAL.lock().unwrap();
        // Whatever the current state, stopping lands on Stopped at beat 0.
        let view = transport_stop().unwrap();
        assert_eq!(view.state, "Stopped");
        assert_eq!(view.position_beats, 0.0);
        assert_eq!(view.position_samples, 0);
        // Pausing a stopped transport leaves it stopped.
        let view = transport_pause().unwrap();
        assert_eq!(view.state, "Stopped");
    }
}
