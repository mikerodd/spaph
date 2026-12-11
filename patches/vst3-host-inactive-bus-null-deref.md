# vst3-host: inactive audio buses expose null channel pointers, crashing non-conforming plugins

## Affected crate
`vst3-host` (https://github.com/HelgeSverre/rust-vst3-host/), `src/internal/plugin_impl.rs`.

## Summary
When a plugin declares an audio bus that is not default-active (for example a sidechain
input), `activate_default_buses` leaves it inactive, and `build_typed_sample_buffers`
allocates a channel-pointer array for that bus but fills it with `null` pointers. The VST3
spec permits null pointers for inactive buses, so this is spec-compliant. However, some
plugins (e.g. Amplitude Imposer by ndc Plugs) dereference those pointers unconditionally
during `process()` even though the bus is inactive, causing a segmentation fault.

## Reproduction
Load `AmplitudeImposer.vst3` (or any plugin with a non-default-active sidechain bus) and
process one (silent) block through the flat `AudioBuffers` path:

    let mut instance = Vst3Factory::load_with_class(path, None)?;
    instance.set_sample_rate(48000.0);
    instance.set_block_size(512);
    instance.activate()?;
    let inputs = vec![vec![0.0f32; 512]; 2];
    let mut outputs = vec![vec![0.0f32; 512]; 2];
    let inputs: Vec<&[f32]> = inputs.iter().map(|c| c.as_slice()).collect();
    let mut outputs: Vec<&mut [f32]> = outputs.iter_mut().map(|c| c.as_mut_slice()).collect();
    instance.process(&inputs, &mut outputs, 512); // SIGSEGV

The last log line before the crash is "processing one silent block"; the backtrace points
into the plugin's `process()`.

## Root cause
In `build_typed_sample_buffers`, the `side` closure:

    if active.get(index).copied().unwrap_or(false) {
        // point at real storage
    } else {
        bus_pointers.resize(channels, ptr::null_mut()); // <-- null pointers
    }

Inactive buses therefore expose null `channelBuffers32`/`channelBuffers64` entries. A
non-conforming plugin that ignores the activation flag and reads/writes those channels
crashes the host process.

## Proposed fix
Provide real, zeroed (silent) backing storage for inactive buses' channel pointers instead
of null. The bus stays inactive (the host still does not feed or read these channels), so
behaviour for conforming plugins is unchanged, but a plugin that touches an inactive bus
reads silence instead of dereferencing null. This mirrors the defensive approach already
taken by several hosts (and by `AudioBusBuffer`, which allocates channels even for inactive
buses).

Concretely:
- Add `input_dummy` / `output_dummy: Vec<Vec<T>>` fields to `TypedSampleBuffers<T>` (and
  initialize them in the two `create_process_data` construction sites).
- In `side`, for each inactive bus channel, push a zeroed `Vec<T>` into `dummy` and store
  its pointer in `bus_pointers`.
- Clear `output_dummy` in `clear_outputs()` so stale data never accumulates.

The flat buffer count (`samples.inputs`/`samples.outputs`) still covers active channels
only, so `copy_inputs_from` / `copy_outputs_to` / `copy_bus_outputs_to` indexing is
unchanged. `input_channel_count()` / `output_channel_count()` are unchanged.

## Test update
`typed_buffers_give_inactive_buses_an_array_of_null_channel_pointers` is renamed to
`typed_buffers_give_inactive_buses_an_array_of_silent_channel_pointers` and its assertion
changes from "all pointers are null" to "all pointers are non-null" for the inactive bus.
All other assertions (array lengths, active-bus pointers non-null) stay the same.

## Notes
This does not activate sidechain buses or route audio to them; it only prevents the null
dereference. Full multi-bus/sidechain support is a separate feature.
