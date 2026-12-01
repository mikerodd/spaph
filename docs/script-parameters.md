# Script parameters: requirements

Status: requirements agreed, not implemented.

## Goal

Load the same plugin more than once, and assign each instance its own MIDI channel and audio device, from a single reusable script. spaph is simple, CLI, and gig oriented: a show is a set of explicit scripts, not a generic programming language.

## Requirements

1. **Alias as a parameter.** `alias=<name>` sets the plugin alias, so one script can load several instances (`strum1`, `strum2`).
2. **MIDI channel as a parameter.** `midi=<1-16>` routes the plugin to one MIDI channel. Optional: when absent, the plugin receives all channels (the same as `midi connect <port> <plugin>` today).
3. **Audio device as a parameter.** `device=<name or index>` is passed to `audio connect`. Names are preferred (see "Backend and device" below).
4. **Explicit names.** Every parameter is `key=value`. No positional arguments.
5. **Scripts own their parameters.** The script declares the parameters it accepts. The caller passes them, and the script does not guess.
6. **Folders by behaviour.**
   - `scripts/multiple/`: parameterised scripts, never `plugin unload all`.
   - `scripts/unique/`: scripts that start with `plugin unload all`.
   Only scripts that really need a clean state unload everything.
7. **Caller handles cleanup.** Unloading is the caller's decision, not an implicit side effect of a parameterised script.
8. **Backward compatible.** Calls with no parameters and existing scripts behave exactly as before. Existing TouchOSC buttons keep working.

## Syntax (proposed)

Caller (console, script or OSC):

```
load scripts/multiple/strum.spaph alias=strum2 midi=2 device="Scarlett"
load scripts/multiple/strum.spaph alias=strum1 device="Scarlett"
```

Script declares parameters with `# param` headers, and uses `$name` in its lines:

```
# param alias
# param device
# param midi=
plugin load "c:\program files\vstplugins\strum GS-2.dll" as $alias
midi connect 0 $alias $midi
audio connect $alias $device
```

Rules:

- `key=value` tokens are parsed with the existing `split_args`, so quotes work (`device="Scarlett"`).
- A parameter without a default (`# param alias`) is required. Missing it is an error, and the script stops.
- A parameter with an empty default (`# param midi=`) is optional. When it is not given, the line using it is skipped. (Exact handling of an optional line still to be decided: either skip the line, or substitute an empty value that the command ignores.)
- A parameter the script does not declare is an error, so typos are caught at load time.
- `$name` is substituted only inside script files. OSC strings are not expanded, so `$` in a TouchOSC message keeps its meaning.
- Values for `alias` go through `validate_alias`. A duplicate alias is refused, not replaced.
- Child `load` calls do not inherit parameters. Each script receives only what its caller passed.

## Backend and device

- The backend is chosen at startup (`--audio-backend`, or `audio.backend` in the config). Indices differ between backends and machines, so scripts should not depend on them.
- `audio connect <plugin> <device>` accepts an index from `audio list`, or part of a device name (case-insensitive). A name must match exactly one device, otherwise the command fails.
- Verified on the mini PC under WASAPI: `[0]` Speakers (Realtek), `[1]` Haut-parleurs (Scarlett Solo USB), `[2]` PHL 227E6. Index 0 is not the Focusrite.
- ASIO currently shows only ASIO4ALL v2 in spaph, while Analog Lab lists Realtek ASIO, Thunderbolt ASIO and USB ASIO (Focusrite). ASIO is not usable for gigs until this is investigated.

## Out of scope for this step

- **Per-plugin output pairs** (`out=3` for channels 3/4). Today every armed plugin is mixed to all device channels (`crates/spaph-audio/src/lib.rs`, render loop). Output pairs need an engine change and a multi-channel interface test. Planned as a second step.

## Tested

- Two instances of Strum GS-2 (`strum1`, `strum2`) loaded on Windows; both connected to MIDI alternately, and each received its MIDI signal.

## Open points

1. Optional-parameter handling for lines like `midi connect 0 $alias $midi` (skip the line, or ignore an empty value).
2. ASIO driver enumeration (cpal lists only ASIO4ALL on the mini PC).
3. Whether `out=` is needed for gigs.
