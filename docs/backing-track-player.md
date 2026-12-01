# Backing-track player in spaph

## Goal

Let spaph play a FLAC backing track through the same ASIO stream as the VST output, so the musician hears one mixed signal from one clock. Zynthian live controls playback over OSC, replacing MPD for play-along.

## Why

- The only output is the mini PC headphone jack, feeding one Zynthian input, so mixing must happen on the mini PC.
- ASIO is exclusive per device. Two ASIO clients (spaph and an external player) can't share ASIO4ALL v2.
- WASAPI shared mode adds Windows engine latency that is audible when playing.

## Current state

- spaph runs on `ASIO4ALL v2` at 96–128 frames with no perceptible delay.
- Backing tracks are FLAC, usually 44.1 kHz.
- MPD plays the backing track on WASAPI today.

## Design

### Decoding

- Decode in a worker thread with a `symphonia` decoder (FLAC first; WAV and MP3 later).
- The worker fills a ring buffer. The audio callback only reads from it, so there is no disk or decoding work in real time.
- Stream the file; never load the whole track into memory.

### Sample rate

- Default: resample 44.1 kHz files to the device rate with `rubato`.
- Alternative to test first: open the device at 44.1 kHz if ASIO4ALL accepts it. This avoids resampling entirely.

### Mixing and transport

- In the callback, sum the player output (with its own gain) into the plugin output before writing to the ASIO buffers.
- States: stopped, playing, paused. Position is tracked in frames.
- Operations: load, play, pause, stop, seek to 0, seek ±10 s.

### Control

- OSC on spaph's existing port (9000):
  - `/backing/load <file>`
  - `/backing/play`, `/backing/pause`, `/backing/stop`
  - `/backing/begin`
  - `/backing/seek <seconds>` (relative)
- Console commands with the same names, for testing without Zynthian.
- Config key `backing_dir` in `spaph.json`. File names from zynthian-live's `play_along` field are relative to it.

### zynthian-live changes

- Replace the MPD TCP client with an OSC sender. The existing `pyliblo3` / liblo dependency is already used by `zs3_handler.py`.
- Keep the MPD client until the OSC path is verified, then remove it.
- The UI, the toggle, the track mapping, and the icon buttons stay the same.

## Milestones

1. **M1: playback only.** Decode and play one FLAC through ASIO4ALL v2 via a console command. Check for glitches at 96 and 128 frames.
2. **M2: mixing.** Mix with the VST output. Add pause, stop, begin, and relative seek.
3. **M3: OSC control.** Accept the OSC messages. Switch zynthian-live to OSC behind a config flag.
4. **M4: resampling and cleanup.** Add 44.1 → device-rate conversion if M1 showed that the device can't run at 44.1 kHz. Remove the MPD path once the new one is verified.

## Tests

- Unit tests: transport state machine, frame position, seek clamping, mixer gain.
- A short FLAC fixture for decoder tests.
- Manual checks on Windows: glitch test at 96 and 128 frames, play-along with the Strum GS-2 and with Kontakt, and a 10-minute track to check memory.

## Risks and open questions

- Whether ASIO4ALL v2 accepts 44.1 kHz. If it doesn't, we must resample.
- CPU cost of decoding and resampling on the mini PC while a VST runs.
- Whether ASIO4ALL is exclusive on the device. If it is, the Windows mixer can't play anything else at the same time, which is fine for play-along.
- Whether backing tracks need mono or multichannel files.
- Whether the musician needs a visible position display on the Zynthian side.
