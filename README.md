# spaph — Simple Portable Audio Plugins Host

GPLv3 CLI host for VST2/VST3 audio plugins, with OSC remote control and per-plugin volume.

## Build requirements

- Rust (edition 2024) via rustup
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
`--config`, `--sample-rate`, `--buffer-size`, `--audio-device`, `--audio-backend`, `--log-level`, `--osc-port`, `--web`, `--web-port`.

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
starting with `#` are ignored. A relative `script` path is relative to the config file.

```
# startup.spaph
plugin load /usr/lib/vst/amsynth_vst.so
select 1 5
connect audio 1 0 48000 256
```

- If a command fails, spaph prints the line and exits with code 1.
- `quit` ends the script; the program keeps running and opens the prompt.
- `midi listen` is interactive only: it is skipped with a warning in a script.
- `load <script> [name=value ...]` runs another script, path relative to the config file. It nests
  up to 8 levels. See "Script parameters" below.
- `plugin unload all` unloads every plugin, disconnecting its audio and MIDI.
- `plugin connect <src> <dst>` feeds the output of plugin `src` into the audio input of plugin
  `dst` (mono and stereo; stereo to mono is summed at -3 dB). `plugin disconnect <dst>` removes
  that input. Connections are explicit only: nothing is connected implicitly. A plugin is heard
  on the output only if it is connected with `audio connect`, so a chain ending in an effect
  needs `audio connect <effect> <device>`. A plugin can feed several targets, but each target has
  one source. Cycles are rejected. Unloading a plugin removes its links.
- `plugin load <path> as <name>` gives a plugin an alias. Any command that takes a plugin id
  also accepts the alias, e.g. `midi connect 0 synth`. Aliases are case-sensitive, must start
  with a letter or `_`, may contain letters, digits, `_` and `-`, and cannot be `all`. An alias
  is released when its plugin is unloaded, so it can be reused. Numeric ids keep working.

### Script parameters

A script can take parameters, so one script can load the same plugin several times with a
different alias, MIDI channel or audio device. The script declares its parameters with `# param`
lines and uses them as `$name`. The caller passes values with `load`, as `name=value` pairs
(no positional arguments and no `--` flags):

```
# scripts/multiple/strum.spaph
# param alias
# param device
# param midi=
plugin load "c:\program files\vstplugins\strum GS-2.dll" as $alias
midi connect 0 $alias $midi
audio connect $alias $device
```

```
load scripts/multiple/strum.spaph alias=strum1 device='Scarlett Solo USB'
load scripts/multiple/strum.spaph alias=strum2 midi=2 device='Scarlett Solo USB'
```

- `# param name` is required. `# param name=` is optional and empty when not given.
  `# param name=value` is optional with `value` as its default.
- Quote a value that contains spaces with `'` or `"`. The quotes are not part of the value.
- An empty optional value disappears from its line. So `midi connect 0 $alias $midi` connects all
  MIDI channels when `midi=` is not given, and channel 2 for `midi=2`. Channels are numbered 1 to 16.
- `audio connect` takes a device index from `audio list`, or part of a device name, which must
  match exactly one device (case-insensitive).
- A missing required parameter, an unknown or repeated parameter, a `$name` the script does not
  declare, or parameters for a script without `# param` lines is an error. The error is reported
  before any command of the script runs.
- A script without `# param` lines is run as before, and its `$` characters are not changed.
- Parameters are not passed on to nested `load` calls; pass them again if needed.
- `$name` is substituted only in script files, never in OSC messages.

## OSC

Commands sent to `/spaph/command` (string argument) run on the console thread, so
`plugin show` / `hide` work over OSC. Output is printed to the console. `quit` is ignored
over OSC, and `midi listen` is skipped.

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

See [`docs/windows-vst3-probe.md`](docs/windows-vst3-probe.md) for the current Windows OB-Xd
investigation and what to capture.

## Documentation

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
