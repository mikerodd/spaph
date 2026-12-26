

# spaph — Simple Portable Audio Plugins Host
[![GitHub release](https://img.shields.io/github/v/release/mikerodd/spaph)](https://github.com/mikerodd/spaph/releases)
[![License](https://img.shields.io/badge/license-GPL--3.0-blue.svg)](LICENSE)
[![CI](https://github.com/mikerodd/spaph/actions/workflows/build.yml/badge.svg)](https://github.com/mikerodd/spaph/actions/workflows/build.yml)
[![CI](https://github.com/mikerodd/spaph/actions/workflows/pages.yml/badge.svg)](https://github.com/mikerodd/spaph/actions/workflows/pages.yml)

## What is spaph
spaph (Simple Portable Audio Plugin Host) is an audio plugin host dedicated to live music and rehearsals, allowing you to run a headless computer controllable from a tablet.


To achieve this, the plugin container is separated from the graphical interface.
All actions (loading a plugin, connecting it to MIDI, etc.) can be executed:
- on the container locally, via a command line, everything is possible !
- through an OSC (Open Sound Control) call
- via a web API and a dedicated graphical interface (not all actions are available)

Plugin parameters can be saved, as well as the container state (which plugins are loaded, what their connections are, etc.)

All these actions can be grouped into configurable scripts, allowing you to save sessions and chain them together.

Sessions can be grouped in Scenes. when you start a scene, all needed plugins are loaded at startup, so switching from one session to another is immediate.

## Status
spaph is a small personal project, developed with the help of AI, but it's now stable enough to consider using it in rehearsals (avoid concerts for the moment though ;-) )
It is developed in Rust.


## How to use 

### Web

Start with `--web --web-port 8080` and open `http://host:8080`. From the browser you can:
scan available plugins, load/unload, manage favorites, set defaults (MIDI input / audio
output, applied live), and view loaded plugins and their connections. The web client files
are served from `<exe>/web` (override with `SPAPH_WEB_DIR` or `web_dir` in config).

<img width="478" height="436" alt="Capture d’écran du 2026-12-26 22-58-21" src="https://github.com/user-attachments/assets/6be107ee-ded7-4662-b325-95b9864c4270" />
<img width="478" height="436" alt="Capture d’écran du 2026-12-26 22-58-46" src="https://github.com/user-attachments/assets/2b948387-47a4-4d28-94d1-59d48b6aed80" />
<img width="478" height="436" alt="Capture d’écran du 2026-12-26 22-58-55" src="https://github.com/user-attachments/assets/170685dd-a1ae-492e-8e9b-ed93eacacfe0" />
<img width="478" height="436" alt="Capture d’écran du 2026-12-26 22-59-13" src="https://github.com/user-attachments/assets/4f0aa1ea-57a8-4850-abf5-cb24b8342c71" />



### Commande line interface

Type `help` in the prompt for the full command list; see `docs/commands.md` for the
comprehensive reference. A typical flow:

```
plugin scan
plugin load /usr/lib/vst/amsynth_vst.so
midi device midi1 "Minilab 3"
midi connect midi1 1
audio device 0
audio connect 1
plugin list
session save mysession
session load mysession
```

- `plugin load <path>[,<class>] [as <name>] [auto]` loads a plugin (editor opens by default); optional class id, alias, and auto-connect of defaults. Without `as`, the plugin name becomes its alias, with `-2`, `-3`… appended for duplicates.
- `plugin gain <id> <level>` sets host-side output gain for a plugin.
- `midi device <virtual> <name|index>` binds a virtual MIDI device (`midi1`..`midiN`, count fixed at startup with `midi.virtual_count` / `--midi-virtual-count`, default 1) to a real input; `midi device <virtual>` unbinds it, `midi device` lists bindings.
- `midi connect <virtual> <id> [only <range>] [channel] [NOCC|CC|ALL]` connects a virtual MIDI device to a plugin. Scripts/sessions never name real devices.
- `audio device <name|index>` sets the current audio output (restarts the stream).
- `audio connect <id>` connects a plugin to the current audio output.
- `audio master <level>` sets the global master output gain.
- `plugin connect <src> <dst>` chains plugins (src feeds dst).
- `backing load <name>` / `backing gain <level>` load a backing track and set its volume (absolute dB).
- `disconnect all|audio|midi` tears down connections.
- `session save <name>` saves the session (`<name>.zip` → zip, otherwise a directory); `session overwrite <name>` replaces; `session load <name>` restores.
- `plugin list`, `plugin list avail [pattern]`, `plugin list fav [pattern]` list loaded/available/favorite plugins.


### OSC

Commands sent to `/spaph/command` (string argument) run on the console thread, so
`plugin show` / `hide` work over OSC. Output is printed to the console. `quit` is ignored
over OSC, and `midi listen` is skipped.



## Build requirements

- Rust 1.93 or newer (edition 2024) via rustup
- Linux: `libasound2-dev`, `libxcb1-dev` (required); `libjack-jackd2-dev` (optional, for JACK); `libpipewire-0.3-dev` + `clang` (optional, for native PipeWire backend)
- Windows: WASAPI is built in; optional ASIO needs the Steinberg ASIO SDK
- macOS: CoreAudio (future)

## Build

Web UI support is an optional feature:

```sh
cargo build --release --features web
```

Native PipeWire backend (optional):
```sh
cargo build --release --features web,spaph-audio/pipewire
```
(requires `libpipewire-0.3-dev` and `clang`).

ASIO (Windows, optional, manual build):
```sh
cargo build --release --features web,spaph-audio/asio
```
(requires the Steinberg ASIO SDK; download from https://www.steinberg.net/asiosdk and set `CPAL_ASIO_DIR`).

## Run

The audio stream starts at launch (silence when no plugin is connected), so the
host appears as a node named `spaph` in PipeWire/Helvum immediately.

Portable layout:

```text
start.sh / start.bat
spaph / spaph.exe
config/spaph.json
state/plugin-index.json
state/plugin-favorites.json
web/
```

```sh
./target/release/spaph                 # uses <exe>/config/spaph.json, then ./config/spaph.json
./target/release/spaph --config rig.json
./target/release/spaph --web --web-port 8080
```

Packaged builds also include a launcher in the package root:

- `start.sh` on Linux
- `start.sh` on Linux PipeWire, adding `--audio-backend pipewire`
- `start.bat` on Windows

The launchers `cd` to their own directory, so the portable `config/`, `state/`
and `web/` layout works from any working directory. They start with
`--log-level info --web --web-port 8090`. Override those defaults with
`SPAPH_LOG_LEVEL` and `SPAPH_WEB_PORT` (and `SPAPH_AUDIO_BACKEND` on Linux
PipeWire). Extra arguments are forwarded to spaph; use the environment
variables for settings the launcher already supplies.

Command-line options override the configuration file:
`--config`, `--script`, `--sample-rate`, `--buffer-size`, `--audio-device`, `--audio-backend`, `--log-level`, `--osc-port`, `--web`, `--web-port`.

The web client files are served from `<exe>/web` by default. Set `SPAPH_WEB_DIR`
to override that path, or set `web_dir` in `spaph.json` (relative to the config file).

## Audio backends

`backend list` shows the backends available on the platform. On Linux the
default is PulseAudio compatibility, which connects to PipeWire; with
`--features spaph-audio/pipewire` the native PipeWire backend is used instead.

On Windows the default is WASAPI. Set `audio.backend` (or `--audio-backend asio`)
to use ASIO; it is reported as available only when a driver such as ASIO4ALL is
installed. The name must match a backend listed by `backend list`.

## Configuration file (`config/spaph.json`)

Every field is optional; unset fields use built-in defaults.

```json
{
  "audio": { "sample_rate": 48000, "buffer_size": 256, "device_index": 0, "backend": "wasapi" },
  "osc": { "port": 9000 },
  "midi": { "virtual_count": 3 },
  "log_level": "info",
  "script": "startup.spaph",
  "web_dir": "../web",
  "plugin_dirs": ["C:/Program Files/Common Files/VST3"]
}
```

The default config is looked up at `<exe>/config/spaph.json`, then
`./config/spaph.json`. `--config` overrides it. Generated state
(`plugin-index.json`, `plugin-favorites.json`) lives in `<exe>/state/`, or in
`state/` next to the selected config directory. The directory must be writable.

Sample configs are in `config/spaph.linux.json` and `config/spaph.windows.json`.
Use forward slashes in Windows JSON paths or escape backslashes. A leading `~`
in `plugin_dirs` is expanded to the user's home directory, so `~/.vst3` works
without repeating the absolute path.

Unknown keys are an error. Precedence: command line > file > default.

## Startup script

The script is a text file with one prompt command per line. Blank lines and lines
starting with `#` are ignored. Set it in the config with `"script"`, or pass
`--script <FILE>` on the command line to override the config (for example to share
one `spaph.json` between venues while choosing a per-venue script). A relative
script path is resolved against the working directory, then the config file's
folder.

```
# startup.spaph
plugin load /usr/lib/vst/amsynth_vst.so
plugin preset select 1 5
audio connect 1
```

Sample rate and buffer size are set globally via the config (`audio.sample_rate`,
`audio.buffer_size`) or `--sample-rate` / `--buffer-size`, not per connection.

- If a command fails, spaph prints the line and exits with code 1.
- `quit` ends the script; the program keeps running and opens the prompt.
- `midi listen` is interactive only: it is skipped with a warning in a script.
- `exec <script> [name=value ...]` runs another script, path relative to the config file. It nests
  up to 8 levels. See "Script parameters" below.
- `plugin unload all` unloads every plugin, disconnecting its audio and MIDI.
- `plugin connect <src> <dst>` feeds the output of plugin `src` into the audio input of plugin
  `dst` (mono and stereo; stereo to mono is summed at -3 dB). `plugin disconnect <dst>` removes
  that input. Connections are explicit only: nothing is connected implicitly. A plugin is heard
  on the output only if it is connected with `audio connect`, so a chain ending in an effect
  needs `audio connect <effect>`. A plugin can feed several targets, but each target has
  one source. Cycles are rejected. Unloading a plugin removes its links.
- `plugin load <path> as <name>` gives a plugin an alias. Any command that takes a plugin id
  also accepts the alias, e.g. `midi connect midi1 synth`. Aliases are case-sensitive, must start
  with a letter or `_`, may contain letters, digits, `_` and `-`, and cannot be `all`. An alias
  is released when its plugin is unloaded, so it can be reused. Numeric ids keep working.

### Sessions

A session captures the currently loaded plugins, their connections (MIDI, audio, plugin-to-plugin),
gain, and plugin state, and writes them as a runnable script:

```
session save <name>          # <name> without .zip → directory; <name>.zip → zip archive
session overwrite <name>     # replace an existing session
session load <name>          # directory or .zip (zips are extracted to a temp dir)
```

This creates `<name>/session.spaph` (or a `.zip` containing it) plus one state file per
plugin (`plugin_<n>.fxp` for VST2, `plugin_<n>.vstpreset` for VST3). Relative names are
written under the first `script_dirs` entry (anchored to the working directory); absolute
paths are used as-is. The script starts with `plugin unload all`, so loading it reproduces
the session from a clean slate. `session load` resolves relative names against the working
directory first, then `script_dirs`.

Session names must not contain path separators or characters invalid on Windows
(`* ? " < > | : \ /`), nor be `.` or `..`.

Sessions are portable: preset paths are stored relative to the script, audio uses the
default output device, and MIDI connections name virtual devices (`midi1`..`midiN`) bound
to real inputs at startup with `midi device`, so a session directory can be moved (or zipped
with `--zip`) and reloaded anywhere spaph can find the plugins.

### Script parameters

A script can take parameters, so one script can load the same plugin several times with a
different alias, MIDI channel or audio device. The script declares its parameters with `# spaph: param`
lines and uses them as `$name`. The caller passes values with `load`, as `name=value` pairs
(no positional arguments and no `--` flags):

```
# scripts/multiple/strum.spaph
# spaph: param alias
# spaph: param midi=
plugin load "c:\program files\vstplugins\strum GS-2.dll" as $alias
midi connect midi1 $alias $midi
audio connect $alias
```

```
exec scripts/multiple/strum.spaph alias=strum1
exec scripts/multiple/strum.spaph alias=strum2 midi=2
```

- `# spaph: param name` is required. `# spaph: param name=` is optional and empty when not given.
  `# spaph: param name=value` is optional with `value` as its default.
- Quote a value that contains spaces with `'` or `"`. The quotes are not part of the value.
- An empty optional value disappears from its line. So `midi connect midi1 $alias $midi` connects all
  MIDI channels when `midi=` is not given, and channel 2 for `midi=2`. Channels are numbered 1 to 16.
- `audio connect <id>` connects the plugin to the current audio output (set at startup with
  `--audio-device`, with `audio device <name|index>`, or via the web defaults). The device is
  not stored in the session, so sessions stay portable.
- A missing required parameter, an unknown or repeated parameter, a `$name` the script does not
  declare, or parameters for a script without `# spaph: param` lines is an error. The error is reported
  before any command of the script runs.
- A script without `# spaph: param` lines is run as before, and its `$` characters are not changed.
- Parameters are not passed on to nested `load` calls; pass them again if needed.
- `$name` is substituted only in script files, never in OSC messages.


### Diagnosing a plugin that crashes on load

A plugin can crash the host while it is loading. On Windows a launcher started by
double-clicking `start.bat` closes its console, so this looks like spaph exiting silently.
Load the plugin in an isolated child process instead:

```sh
spaph --probe "C:\Program Files\Common Files\VST3\OB-Xd 3.vst3"
```

The child runs with debug logging, prints every load step, and the parent reports the exit
or exception code (for example `0xC0000005` for an access violation). The last line before
the crash shows where it happened. `--probe-class <ID>` selects a class in a bundle that
contains several, and `--probe-com` initialises a COM/OLE apartment in the child (Windows)
to test whether the plugin needs one.

For a normal run, start spaph from a terminal rather than by double-clicking `start.bat`,
use `--log-level debug`, and redirect the output to a file. On Windows,
`procdump -e -ma spaph.exe` can also capture a crash dump for WinDbg.

## Documentation

The project's GitHub Pages site is at <https://mikerodd.github.io/spaph/> (source in `web/`).

Build the API docs, including private items, with source pages whose identifiers link to
their definitions:

```sh
cargo run --package xtask -- docs
```

(or `cargo xtask docs` with the alias `xtask = "run --package xtask --"` in
`.cargo/config.toml`). This opens the docs in the browser. `--no-open` only builds them, and any other arguments
are passed to `cargo doc`. `--generate-link-to-definition` is still an unstable rustdoc
feature, so the task uses nightly when it is installed and otherwise sets
`RUSTC_BOOTSTRAP=1` on the current toolchain
(`rustup toolchain install nightly` avoids that workaround).

## License

GPLv3 or later.
