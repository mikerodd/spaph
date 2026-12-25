# spaph command reference

This document describes the interactive command language used by spaph at the
prompt, in scripts (`*.spaph`), and over OSC (`/spaph/command`).

## General rules

- One command per line.
- Arguments are split on whitespace; `"..."` and `'...'` quote arguments
  containing spaces. The opening and closing quote must be the same character.
- Lines starting with `#` are comments in scripts.
- Scripts may declare parameters with `# spaph: param name[=default]`; callers pass
  them as `name=value` after the script name in `exec`.
- `quit` / `exit` end the current script (or the program at the top level).
- There are no `--` flags. Options are expressed as keywords or positionals.
- Some commands consume the rest of the line as one value:
  - `audio device <name...>`
  - `midi device <virtual-device> <name...>`
  - `backing load <name...>`
  These must be the last thing on the line.
- Plugin references (`<id>`, `<plugin>`) may be a numeric id or an alias.

## Global commands

| Command | Description |
|---|---|
| `help` | Print the command list. |
| `quit`, `exit` | Exit the shell (or stop the current script). |
| `disconnect all` | Disconnect all audio and MIDI connections. |
| `disconnect audio` | Disconnect all audio connections. |
| `disconnect midi` | Disconnect all MIDI connections. |
| `backend list` | List audio backends and availability. |
| `exec <script> [name=value...]` | Run a script, passing parameters. |
| `session save <name>` | Save session to a directory, or a `.zip` if `<name>` ends in `.zip`. |
| `session overwrite <name>` | Replace an existing saved session. |
| `session load <name>` | Load a saved session (directory or `.zip`). |

## plugin

| Command | Description |
|---|---|
| `plugin load <path>[,<class>] [as <name>] [auto]` | Load a plugin. Optional class id after a comma, optional alias (defaults to the plugin name, with `-2`, `-3`… for duplicates), optional auto-connect to the current audio output and `midi1`. |
| `plugin classes <path>` | List classes contained in a VST3 bundle. |
| `plugin scan` | Scan `plugin_dirs` and rebuild `plugin-index.json`, stored in `state` subdirectory. |
| `plugin list` | List loaded plugins. |
| `plugin list avail [pattern]` | List available plugins from the index. |
| `plugin list fav [pattern]` | List favorite plugins. |
| `plugin fav add <name-or-path>` | Add a plugin to favorites. |
| `plugin fav remove <name-or-path>` | Remove a plugin from favorites. |
| `plugin connect <src> <dst>` | Feed plugin `<src>` output into plugin `<dst>` audio input. |
| `plugin disconnect <dst>` | Remove the audio input link of plugin `<dst>`. |
| `plugin unload <id\|all>` | Unload a plugin, or all plugins. In scene mode, unload moves plugins to the pool (instances survive for later sessions); outside scene mode it destroys them. |
| `plugin show <id>` | Open the plugin editor window. |
| `plugin hide <id>` | Close the plugin editor window. |
| `plugin gain <id> <level>` | Set host-side output gain for a plugin. |
| `plugin preset list <id>` | List presets of a plugin. |
| `plugin preset select <id> <n>` | Select a preset (1-based). |
| `plugin preset scan <dir>` | Scan a directory for preset files. |
| `plugin preset load <id> <file>` | Load a preset file into a plugin. |
| `plugin preset save <id> <file>` | Save current state as a preset file. |
| `plugin param list <id>` | List plugin parameters. |
| `plugin param get <id> <idx>` | Get a parameter value. |
| `plugin param set <id> <idx> <value>` | Set a parameter value. |

## midi

| Command | Description |
|---|---|
| `midi list` | List virtual MIDI devices with their bindings, then the real MIDI input ports. |
| `midi listen <virtual-device> [channel]` | Capture MIDI input from a virtual device; optional channel filter (1..=16). |
| `midi connect <virtual-device> <plugin> [only <range>] [channel] [NOCC\|CC\|ALL] [transpose <offset>]` | Connect a virtual MIDI device to a plugin, with optional note range, channel, event filter, and per-route transpose override. |
| `midi device` | Show the virtual MIDI devices (`midi1`..`midiN`) and the real device each is bound to. |
| `midi device <virtual-device> <name...>` | Bind a virtual device to a real MIDI input (name or index from `midi list`; consumes the rest of the line). Rebinding restarts the bus's plugin subscriptions on the new device. |
| `midi device <virtual-device>` | Disconnect the virtual device from its real input, dropping its plugin subscriptions. |
| `midi disconnect` | Stop all MIDI connections (virtual-device bindings are kept). |
| `midi disconnect <virtual-device> <plugin>` | Disconnect one MIDI connection. |
| `midi disconnect <virtual-device> <plugin> <channel>` | Disconnect one MIDI connection on a channel. |
| `midi stats` | Show MIDI event counters. |
| `midi stats reset` | Reset MIDI event counters. |
| `midi transpose [<offset>]` | Set or show global MIDI transpose in semitones. Filtering uses the original note. |

Notes:
- In `midi connect`, the optional parts must appear in this order:
  1. `only <range>` (for example `only C3-G4`)
  2. channel number (1..=16)
  3. event filter: `NOCC`, `CC`, or `ALL`
- Scripts and sessions only ever name **virtual MIDI devices** (`midi1`, `midi2`, …),
  never real hardware. The number of virtual devices is fixed at startup:
  `midi.virtual_count` in the config file, or `--midi-virtual-count` on the command
  line (default: 1). Bind each one to a real input once, at startup, with
  `midi device midi1 "Minilab 3"` — before any `midi connect` or `session load`
  that uses it, since connecting to an unbound or unknown virtual device is an
  error. Bindings survive `disconnect midi`, session loads, and scene switches,
  and are never written into saved sessions, so sessions stay portable across
  machines and keyboards.

## audio

| Command | Description |
|---|---|
| `audio list` | List audio output devices. |
| `audio connect <id>` | Connect a plugin to the current audio output. |
| `audio disconnect` | Disconnect all audio. |
| `audio disconnect <id>` | Disconnect one plugin from audio. |
| `audio device <name...>` | Set the current audio output device by name or index (restarts the stream). Consumes the rest of the line. |
| `audio master <level>` | Set global master output gain. |

## backing

| Command | Description |
|---|---|
| `backing` | Show backing track status. |
| `backing load <name...>` | Load a backing track (file name; consumes the rest of the line). |
| `backing unload` | Unload the backing track. |
| `backing play` | Start playback. |
| `backing pause` | Pause playback. |
| `backing stop` | Stop playback. |
| `backing begin` | Seek to the beginning. |
| `backing seek <seconds>` | Seek by a relative number of seconds. |
| `backing gain <level>` | Set backing track volume (absolute dB). |

## exec and session

- `exec <script> [name=value...]` runs a script relative to the config file
  folder. Parameters are declared in the script with `# spaph: param`.
- `session save <name>` saves plugins, connections, and state. Relative names
  are written under the first `script_dirs` entry (anchored to the working
  directory); absolute paths are used as-is. It also embeds each loaded
  plugin's state as a sidecar preset snapshot and records the last applied
  preset name, without modifying the curated preset library. If `<name>` ends
  in `.zip`, a zip archive is created; otherwise a directory.
- `session overwrite <name>` replaces an existing saved session.
- `session load <name>` restores a saved session, including its embedded
  snapshots. Relative names resolve against the working directory first (for
  legacy sessions), then `script_dirs`.

## Examples

Basic flow:

```
plugin scan
plugin load /usr/lib/vst/amsynth_vst.so
plugin gain 1 0.8
midi device midi1 "Minilab 3"
midi connect midi1 1
audio device 0
audio connect 1
audio master 0.9
plugin list
session save mysession
session load mysession
```

Plugin chaining:

```
plugin load /usr/lib/vst/amsynth_vst.so as synth
plugin load /usr/lib/vst/reverb.vst3 as reverb
plugin connect synth reverb
audio connect reverb
```

MIDI filtering:

```
midi connect midi1 1 only C3-G4 1 NOCC
```

Backing track:

```
backing load my track.wav
backing gain -6
backing play
```

## Related files

- `docs/grammar.txt` — formal grammar.
- `docs/script-parameters.md` — script parameters.
- `docs/backing-track-player.md` — backing track details.
- `docs/web-api.md` — web API.
