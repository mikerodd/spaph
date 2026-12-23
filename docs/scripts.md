# spaph scripts

Scripts are plain text files (conventionally `*.spaph`) containing one command
per line. They are the normal way to store and recall setups.

## Running scripts

- **Startup script**: set `"script": "startup.spaph"` in the config file, or pass
  `--script <FILE>` on the command line (overrides the config). A relative path is
  resolved against the working directory, then the config file's folder.
- **`exec <script> [name=value...]`**: run a script from the prompt, OSC, or another
  script. Paths are resolved relative to the executable file folder.
- **`session load <name>`**: load a saved session, which is itself a generated script
  (`session.spaph`).

Scripts can be nested up to `MAX_LOAD_DEPTH` (8) levels.

## Comments and metadata

Lines starting with `#` are comments. Metadata uses a `# spaph:` prefix:

```
# spaph: kind=rig          # rig, session, startup, or another kind
# spaph: name=Home         # display name in the catalog and UI
# spaph: description=Studio keyboards
```

`kind` groups scripts for discovery and the UI. Unknown kinds are kept as
`Other`, and a script without metadata is a generic script.

## Parameters

A `# spaph: param` header declares a parameter:

```
# spaph: param name          # required parameter
# spaph: param name=         # optional parameter, empty when not given
# spaph: param name=default  # optional parameter with a default value
```

Parameters are passed by the caller as `name=value` tokens after the script name:

```
exec scripts/multiple/strum.spaph alias=strum2 midi=2 device="Scarlett"
```

Inside the script, use `$name`. It is replaced before the script runs:

```
# spaph: param alias
# spaph: param device
# spaph: param midi=
plugin load "c:\program files\vstplugins\strum GS-2.dll" as $alias
midi connect midi1 $alias $midi
audio connect $alias $device
```

Rules:

- Every parameter is `key=value`. No positional arguments.
- A parameter without a default (`# spaph: param alias`) is required.
- A parameter with `=` (`# spaph: param midi=`) is optional. When it is not given, the
  `$midi` token disappears from the command, so the command behaves as if that
  argument had been omitted.
- A parameter the script does not declare is an error.
- `$name` is substituted only in script files, not in OSC strings.
- Values for `alias` go through alias validation.
- Child `exec` calls do not inherit parameters.


## Device and backend notes

- The audio backend is chosen at startup (`--audio-backend`, or `audio.backend` in
  the config). Indices differ between backends and machines, so scripts should
  prefer device names.
- `audio device <name...>` and `audio connect <id>` accept an index from
  `audio list`, or part of a device name (case-insensitive). A name must match
  exactly one device.
- ASIO enumeration may differ from other hosts; investigate before relying on it
  for gigs.
- MIDI scripts name only virtual devices (`midi1`, `midi2`, …). Bind each to a
  real input once at startup with `midi device midi1 "Minilab 3"` (before any
  `midi connect` or `session load` using it). The count is fixed at startup
  (`midi.virtual_count` in the config, `--midi-virtual-count`, default 1).

## Generated sessions

`session save <name>` writes a `session.spaph` plus sidecar preset files. A
relative `<name>` is written under the first `script_dirs` entry (anchored to
the working directory); an absolute path is used as-is. The header records
`kind=session` and the session name. The script uses the current command
grammar, for example:

```
# spaph: kind=session
# spaph: name=morning
plugin unload all

plugin load "/path/to/plugin.so" as "lead"
# preset: Bass - Deep
plugin preset load "lead" "plugin_1.fxp"

plugin connect "lead" "verb"
midi connect "midi1" "lead" only C3-G4 1 NOCC
audio connect "lead"
plugin gain "lead" 0.8
```

Every sidecar snapshot is embedded in the session, so it stays portable without
the curated preset library. If a library preset was last applied to a plugin,
the save records its name as a `# preset: <name>` comment before the matching
`plugin preset load` line; loading the session shows that name as the session
preset. Without the comment, the snapshot's file stem (`plugin_1`, …) is used.

`session load <name>` then runs that script. Relative load names resolve
against the working directory first, then the configured `script_dirs`.


## Examples

Parameterised script (`scripts/multiple/strum.spaph`):

```
# spaph: param alias
# spaph: param device
# spaph: param midi=
plugin load "c:\program files\vstplugins\strum GS-2.dll" as $alias
midi connect midi1 $alias $midi
audio connect $alias $device
```

Caller:

```
exec scripts/multiple/strum.spaph alias=strum1 device="Scarlett"
exec scripts/multiple/strum.spaph alias=strum2 midi=2 device="Scarlett"
```

## Related files

- `docs/commands.md` — command reference.
- `docs/grammar.txt` — formal grammar.

