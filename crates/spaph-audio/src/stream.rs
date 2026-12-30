//! The cpal output stream, its restart logic, and stream lifecycle.

use crate::device::{
    current_host, ensure_pulse_prop, get_buffer_size, get_device_index, get_master_gain,
    get_sample_rate, list_devices, set_buffer_size, set_device_index, set_sample_rate,
};
use crate::graph::{LINKS, active_list, lock_instance, route_channels, topological_order};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use spaph_types::{MidiEvent, Result, SpaphError};
use std::sync::{Arc, Mutex};

// Output stream (process-wide, so any thread such as the OSC server can restart it)
// ---------------------------------------------------------------------------

// The stream is kept only so it stays alive; it is never read.
struct StreamSlot(#[allow(dead_code)] cpal::Stream);

// SAFETY: the stream is only created, replaced or dropped while holding STREAM's lock.
// cpal drives its callback on its own thread; this handle is never used for audio work.
unsafe impl Send for StreamSlot {}

static STREAM: Mutex<Option<StreamSlot>> = Mutex::new(None);

/// Renders one block of interleaved f32 samples.
type Render = Arc<dyn Fn(&mut [f32]) + Send + Sync>;

static STREAM_RESTART_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static STREAM_RETRY_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static USE_DEFAULT_BUFFER: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn request_stream_restart() {
    use std::sync::atomic::Ordering;
    if STREAM_RESTART_PENDING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let retries = STREAM_RETRY_COUNT.fetch_add(1, Ordering::SeqCst) + 1;
        if retries > 3 {
            tracing::error!(
                "audio stream failed repeatedly ({} attempts); giving up",
                retries
            );
            STREAM_RESTART_PENDING.store(false, Ordering::SeqCst);
            return;
        }
        tracing::warn!("restarting audio stream (attempt {})", retries);
        // After a reset, prefer the device's default buffer size.
        USE_DEFAULT_BUFFER.store(true, Ordering::SeqCst);
        stop_stream();
        if let Err(e) = start_stream() {
            tracing::error!("audio stream restart failed: {}", e);
        } else {
            STREAM_RETRY_COUNT.store(0, Ordering::SeqCst);
        }
        STREAM_RESTART_PENDING.store(false, Ordering::SeqCst);
    });
}

/// Open an output stream whose samples have type `T`. The f32 block from `render` is
/// converted per callback, so devices that only accept integer samples (e.g. ASIO4ALL, i32)
/// work the same as f32 devices.
fn open_stream_typed<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    render: Render,
) -> std::result::Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let mut scratch: Vec<f32> = Vec::new();
    device.build_output_stream::<T, _, _>(
        *config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            scratch.resize(data.len(), 0.0);
            render(&mut scratch);
            for (out, sample) in data.iter_mut().zip(scratch.iter()) {
                *out = T::from_sample(*sample);
            }
        },
        |e| {
            tracing::error!("audio stream error: {}", e);
            request_stream_restart();
        },
        None,
    )
}

fn open_stream(
    device: &cpal::Device,
    format: cpal::SampleFormat,
    config: &cpal::StreamConfig,
    render: Render,
) -> Result<cpal::Stream> {
    let result = match format {
        cpal::SampleFormat::F32 => open_stream_typed::<f32>(device, config, render),
        cpal::SampleFormat::F64 => open_stream_typed::<f64>(device, config, render),
        cpal::SampleFormat::I8 => open_stream_typed::<i8>(device, config, render),
        cpal::SampleFormat::I16 => open_stream_typed::<i16>(device, config, render),
        cpal::SampleFormat::I24 => open_stream_typed::<cpal::I24>(device, config, render),
        cpal::SampleFormat::I32 => open_stream_typed::<i32>(device, config, render),
        cpal::SampleFormat::I64 => open_stream_typed::<i64>(device, config, render),
        cpal::SampleFormat::U8 => open_stream_typed::<u8>(device, config, render),
        cpal::SampleFormat::U16 => open_stream_typed::<u16>(device, config, render),
        cpal::SampleFormat::U24 => open_stream_typed::<cpal::U24>(device, config, render),
        cpal::SampleFormat::U32 => open_stream_typed::<u32>(device, config, render),
        cpal::SampleFormat::U64 => open_stream_typed::<u64>(device, config, render),
        other => {
            return Err(SpaphError::Audio(format!(
                "unsupported sample format {:?}",
                other
            )));
        }
    };
    result.map_err(|e| SpaphError::Audio(e.to_string()))
}

pub fn start_stream() -> Result<()> {
    // Capture the device list before the stream loads its driver (ASIO allows only one loaded
    // driver at a time, and enumeration stops at the first driver that is already loaded).
    // Done before taking the STREAM lock, since list_devices checks it.
    let _ = list_devices();
    let mut slot = STREAM.lock().unwrap();
    if slot.is_some() {
        return Ok(());
    }
    ensure_pulse_prop();
    let host = current_host()?;
    let device_index = get_device_index();
    let device = match device_index {
        Some(i) => host
            .output_devices()
            .map_err(|e| SpaphError::Audio(e.to_string()))?
            .nth(i)
            .ok_or_else(|| SpaphError::Audio(format!("no audio device at index {}", i)))?,
        None => host
            .default_output_device()
            .ok_or_else(|| SpaphError::Audio("no default output device".into()))?,
    };
    let sample_rate = get_sample_rate();
    crate::transport::transport_set_sample_rate(sample_rate as f64);
    let buffer_size = get_buffer_size();
    let default_cfg = device
        .default_output_config()
        .map_err(|e| SpaphError::Audio(e.to_string()))?;
    let channels = default_cfg.channels() as usize;
    let sample_format = default_cfg.sample_format();

    let active = active_list();
    let channels_c = channels;

    // Scratch buffers reused across blocks (one set per stream), so the audio thread does not
    // allocate the sample buffers on every block.
    #[derive(Default)]
    struct Scratch {
        // [node][channel][frame]: each node's output for the current block
        outs: Vec<Vec<Vec<f32>>>,
        // [channel][frame]: input of the node being rendered
        ins: Vec<Vec<f32>>,
    }
    let scratch = Mutex::new(Scratch::default());

    // Renders one block as f32; converted to the device's sample format by `open_stream`.
    // Nodes run in link order, so a node's input is its source's output for this block.
    // Only armed nodes are mixed to the device.
    let render = move |data: &mut [f32]| {
        data.fill(0.0);
        let frames = data.len().checked_div(channels_c).unwrap_or(0);
        if frames == 0 {
            return;
        }
        let active = match active.try_lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let links = match LINKS.try_lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        let mut sc = scratch.lock().unwrap();
        let Scratch { outs, ins } = &mut *sc;
        let master = get_master_gain();

        // Index in `active` of each node's source, if the source is in the graph.
        let sources: Vec<Option<usize>> = active
            .iter()
            .map(|node| {
                links
                    .iter()
                    .find(|(target, _)| *target == node.id)
                    .and_then(|(_, source)| active.iter().position(|p| p.id == *source))
            })
            .collect();
        let order = topological_order(&sources);

        // Advance the host transport by this block. The realtime clock bytes
        // it produced go to every node below, and its context is applied to
        // each instance before it processes (VST3 transport, tempo-synced DSP).
        let (clock_bytes, transport) = crate::transport::advance_transport(frames as u64);
        let clock_events: Vec<MidiEvent> = clock_bytes
            .iter()
            .map(|b| MidiEvent {
                timestamp: 0,
                data: vec![*b],
            })
            .collect();
        let transport_ctx = spaph_plugin::TransportContext {
            playing: transport.state == crate::transport::TransportState::Playing,
            bpm: transport.bpm,
            time_signature_numerator: transport.time_signature_numerator,
            time_signature_denominator: transport.time_signature_denominator,
            position_samples: transport.position_samples,
            position_beats: transport.position_beats,
            version: transport.version,
        };

        if outs.len() < active.len() {
            outs.resize_with(active.len(), Vec::new);
        }

        for &idx in &order {
            let node = &active[idx];
            let po = node.num_outputs.max(1);
            let nt = node.num_inputs;

            // Input: the source's output for this block, mapped to this node's channel count.
            if ins.len() < nt {
                ins.resize_with(nt, Vec::new);
            }
            for ch in ins.iter_mut().take(nt) {
                if ch.len() < frames {
                    ch.resize(frames, 0.0);
                }
            }
            {
                let mut dst: Vec<&mut [f32]> =
                    ins.iter_mut().take(nt).map(|b| &mut b[..frames]).collect();
                match sources[idx] {
                    Some(sidx) => {
                        let src: Vec<&[f32]> = outs[sidx]
                            .iter()
                            .filter(|b| b.len() >= frames)
                            .map(|b| &b[..frames])
                            .collect();
                        route_channels(&src, &mut dst);
                    }
                    None => route_channels(&[], &mut dst),
                }
            }

            // Output buffers for this node, cleared so a node that is skipped below is silent.
            let out_bufs = &mut outs[idx];
            out_bufs.resize_with(po, Vec::new);
            for b in out_bufs.iter_mut() {
                if b.len() < frames {
                    b.resize(frames, 0.0);
                }
                b[..frames].fill(0.0);
            }

            // Lock the instance first. If another thread holds it, leave the queued MIDI
            // events where they are and try again on the next block; taking them first would
            // throw them away (lost note-offs).
            let mut inst = lock_instance(&node.instance);
            // Never block the audio thread on the queue: if the MIDI thread is pushing right
            // now, play this block without new events and deliver them on the next one.
            let queued: Vec<MidiEvent> = node
                .midi_queue
                .try_lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            // Clock bytes are generated here, not routed: they stay out of the
            // delivered-MIDI stats (24 per beat would swamp note counts).
            spaph_types::midi_stats::on_delivered(&queued);
            inst.set_transport(transport_ctx);
            // One batch per block: VST2 plugins expect all events of a block in a single
            // effProcessEvents call; sending them one by one can drop earlier events.
            // Clock bytes lead the batch: they describe the start of this block.
            if !clock_events.is_empty() || !queued.is_empty() {
                let mut batch = clock_events.clone();
                batch.extend(queued);
                inst.handle_midi_events(&batch);
            }
            let in_refs: Vec<&[f32]> = ins.iter().take(nt).map(|b| &b[..frames]).collect();
            let mut out_refs: Vec<&mut [f32]> =
                outs[idx].iter_mut().map(|b| &mut b[..frames]).collect();
            inst.process(&in_refs, &mut out_refs, frames);
            drop(inst);

            let gain = node.gain.try_lock().map(|g| *g).unwrap_or(1.0);
            {
                let out = &outs[idx];
                let mut peak = 0.0f32;
                let mut sum_sq = 0.0f64;
                let mut count = 0usize;
                for buf in out.iter() {
                    for &s in &buf[..frames] {
                        let a = s.abs();
                        if a > peak {
                            peak = a;
                        }
                        sum_sq += (s as f64) * (s as f64);
                        count += 1;
                    }
                }
                let mean_square = if count > 0 {
                    (sum_sq / count as f64) as f32
                } else {
                    0.0
                };
                let dt = frames as f32 / sample_rate as f32;
                // The host gain only applies on the path to the audio device.
                node.meter.update(
                    peak,
                    mean_square,
                    dt,
                    if node.to_output { gain } else { 1.0 },
                );
            }

            if node.to_output {
                let out = &outs[idx];
                for f in 0..frames {
                    for c in 0..channels_c {
                        data[f * channels_c + c] += out[c % po][f] * gain * master;
                    }
                }
            }
        }
        // The backing track is added after the plugins, into the same block.
        let stats = spaph_backing::mix_into(data, channels_c);
        let dt = frames as f32 / sample_rate as f32;
        crate::backing_meter().update(stats.peak, stats.mean_square, dt, 1.0);
    };
    let render: Render = Arc::new(render);

    // An explicit buffer size bounds latency. With BufferSize::Default, PipeWire-ALSA may pick
    // very large periods (cpal's ALSA backend notes this), which shows up as seconds of delay.
    // Fall back to Default only if the device refuses the requested size.
    let fixed_config = cpal::StreamConfig {
        channels: channels as u16,
        sample_rate,
        buffer_size: cpal::BufferSize::Fixed(buffer_size as u32),
    };
    let default_config = cpal::StreamConfig {
        channels: channels as u16,
        sample_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let open =
        |config: &cpal::StreamConfig| open_stream(&device, sample_format, config, render.clone());
    let prefer_default = USE_DEFAULT_BUFFER.load(std::sync::atomic::Ordering::Relaxed);
    let stream = if prefer_default {
        open(&default_config).map_err(|e| SpaphError::Audio(e.to_string()))?
    } else {
        match open(&fixed_config) {
            Ok(s) => {
                tracing::info!(
                    "audio stream: {} Hz, {} channels, {:?} samples, buffer {} frames",
                    sample_rate,
                    channels,
                    sample_format,
                    buffer_size
                );
                s
            }
            Err(e) => {
                tracing::warn!(
                    "fixed buffer {} not accepted ({}); using device default buffer",
                    buffer_size,
                    e
                );
                open(&default_config).map_err(|e| SpaphError::Audio(e.to_string()))?
            }
        }
    };
    stream
        .play()
        .map_err(|e| SpaphError::Audio(e.to_string()))?;
    *slot = Some(StreamSlot(stream));
    Ok(())
}

pub fn stop_stream() {
    *STREAM.lock().unwrap() = None;
}

pub fn is_running() -> bool {
    STREAM.lock().unwrap().is_some()
}

/// Switch the output stream to the device at `index` (None = system default).
/// Restarts the stream if needed; on failure the previous device is restored.
pub fn set_output_device(index: Option<usize>) -> Result<()> {
    let previous = get_device_index();
    if previous == index && is_running() {
        return Ok(());
    }
    stop_stream();
    set_device_index(index);
    if let Err(e) = start_stream() {
        set_device_index(previous);
        let _ = start_stream();
        return Err(e);
    }
    Ok(())
}

pub fn ensure_engine(
    sample_rate: Option<u32>,
    buffer_size: Option<u32>,
    device_index: Option<usize>,
) -> Result<()> {
    if let Some(v) = sample_rate {
        set_sample_rate(v);
    }
    if let Some(v) = buffer_size {
        set_buffer_size(v as usize);
    }
    if device_index.is_some() {
        set_device_index(device_index);
    }
    Ok(())
}

pub fn start_stream_with(
    sample_rate: Option<u32>,
    buffer_size: Option<u32>,
    device_index: Option<usize>,
) -> Result<()> {
    ensure_engine(sample_rate, buffer_size, device_index)?;
    start_stream()
}

// ---------------------------------------------------------------------------
