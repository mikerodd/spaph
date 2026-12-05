# Windows VST3 OB-Xd probe

Temporary branch: `windows-vst3-probe`. Pushing to that branch runs the Windows build.

## What the Windows log showed

`spaph --probe "C:\Program Files\Common Files\VST3\OB-Xd.vst3"` loaded OB-Xd Legacy
successfully, but reported:

```text
Prepared buffers: 1 input buses, 1 output buses, 0 input channels, 0 output channels
probe:   0 inputs, 0 outputs, 2162 parameters
probe: no audio outputs; skipping process
```

The same plugin on Linux reports `0 input buses, 1 output bus, 0 input channels,
2 output channels`. The probe skipped processing on Windows, so it did not exercise the
path the normal host uses.

## Root cause

The Windows build advertises an empty main-bus arrangement. `vst3-host` echoed that empty
arrangement back through `setBusArrangements`; the plugin accepted it, leaving the output
bus with `channelCount = 0`. `prepare_buffers` then created an output bus with zero channels
and a null `channelBuffers32` pointer. During normal playback OB-Xd wrote to that null
pointer, which produced an access violation (`0xC0000005`). The launcher's console closed,
so the failure looked like a silent exit.

On Linux the plugin advertises stereo and declines the host's arrangement, so it keeps its
two channels and does not crash.

## What the branch changes

- When the main bus advertises an empty arrangement, propose `kStereo` instead of echoing
  the empty arrangement. Log the original arrangement, the proposed one, and the result.
- In `prepare_buffers`, fall back from `getBusInfo` to `getBusArrangement`. If a bus that
  the host will process still has zero channels, allocate stereo so it never receives a null
  channel-pointer array.
- If no audio output bus is active, activate the main output bus.
- Log each bus's `getBusInfo` result, channel count, flags, and activation state.
- Make `--probe` always process a block. When the plugin advertises no outputs, it forces a
  stereo output buffer, so the probe reproduces the normal host's audio path.
- Tests cover the zero-channel fallback.

## Running it on Windows

Build the Windows artifact from the `windows-vst3-probe` branch (the workflow runs on a push
to that branch, or use **Run workflow** and select the branch). Then:

```bat
spaph.exe --probe "C:\Program Files\Common Files\VST3\OB-Xd.vst3"
spaph.exe --probe "C:\Program Files\Common Files\VST3\OB-Xd 3.vst3"
```

The useful lines are:

```text
plugin bus arrangements: inputs [...], outputs [...]
proposed default bus arrangements: inputs [...], outputs [...]
default setBusArrangements result: 0x...
Prepared buffers: ... channels
probe: processing one silent block
probe: child exit code ...
```

If the probe now exits cleanly, start the normal host from a terminal:

```bat
spaph.exe --log-level debug > spaph-debug.log 2>&1
```

and load the plugin. If it still exits, capture the last ~30 lines plus the
`probe: child ...` line. The last step before the crash distinguishes:

- before `instance created`: module loading, factory creation, COM, missing DLL;
- at `processing one silent block`: audio setup or the plugin's process code;
- after `lifecycle complete; unloading`: teardown / `FreeLibrary` race.

## Separate Linux issue

On Linux, loading OB-Xd Legacy and OB-Xd 3 in the same process still crashes during
operation. That is a different bug: a global ALSA-MIDI destructor in OB-Xd 3 races its own
MIDI thread. It does not explain the Windows failure.
