//! Opening a backing track: probing the container and building the decoder/resampler chain.

use super::*;
use std::fs::File;

pub(super) fn resampler_skip(resampler: Option<&SincFixedIn<f32>>) -> usize {
    resampler.map(|r| r.output_delay()).unwrap_or(0)
}

pub(super) fn audio_err<E: std::fmt::Display>(e: E) -> SpaphError {
    SpaphError::Audio(e.to_string())
}

fn track_duration(params: &symphonia::core::codecs::CodecParameters) -> Option<f64> {
    let rate = params.sample_rate?;
    params.n_frames.map(|frames| frames as f64 / rate as f64)
}

/// Probe the container of `path` (headers only, no decoding) for its duration.
pub fn probe_duration(path: &Path) -> Result<Option<f64>> {
    let (_format, _track_id, params) = open_format(path)?;
    Ok(track_duration(&params))
}

fn open_format(
    path: &Path,
) -> Result<(
    Box<dyn symphonia::core::formats::FormatReader>,
    u32,
    symphonia::core::codecs::CodecParameters,
)> {
    let file = File::open(path)?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            stream,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(audio_err)?;
    let format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| SpaphError::Audio(format!("{}: no audio track", path.display())))?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    Ok((format, track_id, params))
}

/// Open `path` for playback at `out_rate`. Only stereo files are accepted.
pub fn open(path: &Path, out_rate: u32) -> Result<Source> {
    let (format, track_id, params) = open_format(path)?;
    let duration_secs = track_duration(&params);

    let channels = params.channels.map(|c| c.count()).unwrap_or(0);
    if channels != 2 {
        return Err(SpaphError::Audio(format!(
            "{}: backing tracks must be stereo, this file has {} channel(s)",
            path.display(),
            channels
        )));
    }
    let in_rate = params
        .sample_rate
        .ok_or_else(|| SpaphError::Audio(format!("{}: unknown sample rate", path.display())))?;
    let decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(audio_err)?;

    let resampler = if in_rate == out_rate {
        None
    } else {
        let parameters = SincInterpolationParameters {
            sinc_len: 128,
            f_cutoff: 0.95,
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 128,
            window: WindowFunction::BlackmanHarris2,
        };
        let ratio = out_rate as f64 / in_rate as f64;
        Some(SincFixedIn::<f32>::new(ratio, 1.0, parameters, CHUNK_FRAMES, 2).map_err(audio_err)?)
    };
    tracing::info!(
        "backing: {} ({} Hz -> {} Hz)",
        path.display(),
        in_rate,
        out_rate
    );

    let skip = resampler_skip(resampler.as_ref());
    Ok(Source {
        format,
        decoder,
        track_id,
        resampler,
        pending: [Vec::new(), Vec::new()],
        end_of_stream: false,
        skip,
        fed: 0,
        emitted: 0,
        ratio: out_rate as f64 / in_rate as f64,
        duration_secs,
    })
}
