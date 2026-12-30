# Web API (MVP)

Feature-gated: build/run with `--features web`.

```bash
cargo run -p spaph-cli --features web -- --web --web-port 8080
```

The web server runs in-process alongside the normal spaph CLI/REPL.

## Contract

All JSON HTTP responses use a consistent envelope:

```json
{ "ok": true, "data": ... }
```

```json
{ "ok": false, "error": { "code": "BAD_REQUEST", "message": "..." } }
```

- Success: HTTP `2xx`
- Error: HTTP `4xx/5xx` with `ok:false`, `error.code`, `error.message`
- WebSocket `/api/v1/events` messages: `{ "type": "...", "data": ... }`

## Authentication

The API and the `/api/v1/events` WebSocket require a session:

- On startup the server prints a URL and a 6-digit pairing code in the spaph console.
- `POST /api/v1/pair` with `{ "code": "123456" }` exchanges the code for an
  `HttpOnly`, `SameSite=Strict` session cookie.
- The pairing code stays valid for the whole process, so a tablet does not need to
  re-pair during a session.
- The cookie value is persisted in `state/web-session-token`; delete that file to
  revoke every paired device. A tablet therefore stays paired across restarts.
- Scripts may use `Authorization: Bearer <token>` with the same persisted value.
- Static web files are served without authentication; every `/api/v1/*` route except
  `/api/v1/pair` requires it.

Requests with a browser `Origin` header must have an origin whose host matches the
request `Host`.

## Plugin identity

The web API does **not** expose filesystem paths. Plugins are identified by an opaque, deterministic, web-only `plugin_id`.

- `plugin_id` is generated during `plugin scan` and stored as `web_id` in `state/plugin-index.json`.
- It is stable for the same plugin identity (`path + class_id` for VST3 multi-class bundles).
- Old indexes without `web_id` are handled by computing it on read.
- The CLI keeps using paths/names; index/favorites files remain CLI-compatible.

Plugin load and unload requests are run on the console thread, the same thread as CLI commands
and editor windows. That keeps a plugin loaded from the web behaving like one loaded with
`plugin load`, including a later `plugin show`.

## Endpoints

### Pairing

| Method | Path | Request | `data` |
|---|---|---|---|
| POST | `/api/v1/pair` | `{ "code": "123456" }` | `{ "paired": true }` (sets the session cookie) |

### Scripts and scenes

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/kinds` | - | `[{ "id": "rig", "label": "Rigs", "count": 3 }, ...]` |
| GET | `/api/v1/scripts?kind=` | optional kind filter | `[{ "id": "...", "name": "...", "description": null, "kind": "rig", "params": [], "error": null }]` |
| GET | `/api/v1/scenes` | - | `[{ "id": "...", "name": "...", "description": null, "entries": [{ "name": "...", "notes": null, "status": null, "session_id": "...", "session_exists": true, "sheet": false, "sheet_exists": null, "error": null }], "error": null }]` |
| GET | `/api/v1/scenes/{id}` | - | one scene object |
| POST | `/api/v1/scenes/{id}/entries/{idx}/open` | - | Gig-view tap: loads the entry's session (if any) and renders its sheet; `{ status, entry, session_error, sheet: { html, warnings } \| null, sheet_error }` |

Scripts come from `script_dirs`; scenes come from `scene_dirs` and match
`*.scene.json`. IDs are opaque; filesystem paths are not returned.

### Status and performance

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/status` | - | active rig/scene/session, audio output, MIDI bindings |
| GET | `/api/v1/sessions` | - | session catalog with `scenes`, `loadable`, `reason` |
| POST | `/api/v1/sessions/save` | `{ "name": "set1", "overwrite": false }` | `{ "saved": "...", "zip": false, "warnings": [] }` |
| POST | `/api/v1/sessions/{id}/load` | - | updated status |
| GET | `/api/v1/rigs` | - | rig scripts, same shape as `/scripts?kind=rig` |
| POST | `/api/v1/rigs` | `{ "name": "Gig" }` | `{ "rig": <script> }` of the created rig script |
| POST | `/api/v1/rigs/{id}/apply` | - | updated status |
| POST | `/api/v1/scenes/{id}/start` | - | updated status |
| POST | `/api/v1/scenes/end` | - | updated status |

A session outside the active scene is listed with `loadable:false` and loading it returns `409`.A rig script runs normally; if it fails, the rig snapshot (MIDI bindings, audio output,
master gain, transpose) is restored before the error is returned.
`POST /rigs` writes a `kind=rig` script with the current `midi device` bindings (and the
selected audio output, when one is set) into the first `script_dirs` entry, anchored to the
working directory; the name is slugified and an existing file is never overwritten.
`POST /sessions/save` writes relative names into the first `script_dirs` entry, anchored
to the working directory (absolute paths are used unchanged), like `session save` in the
CLI. This keeps saved sessions visible in the session catalog.

### Devices / defaults

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/midi/inputs` | - | `["MIDI port", ...]` |
| GET | `/api/v1/midi/bindings` | - | `[{ "bus": "midi1", "device": "..." }, ...]` |
| PUT | `/api/v1/midi/bindings/{bus}` | `{ "device": "MIDI port" }` | updated status |
| DELETE | `/api/v1/midi/bindings/{bus}` | - | updated status |
| GET | `/api/v1/audio/outputs` | - | `["Audio device", ...]` |
| GET | `/api/v1/audio/backends` | - | `{ "backends": [{ "name": "alsa", "available": true, "in_use": true }], "sample_rate": 48000, "buffer_size": 128, "output": "..." }` |
| GET | `/api/v1/defaults` | - | `{ "audio_output": string|null }` |
| PUT | `/api/v1/defaults` | `{ "audio_output": string|null }` | same defaults object |

Defaults constraints:
- Only `audio_output` is accepted (unknown fields rejected, including the removed `midi_input`).
- Defaults apply on next plugin load; existing loaded plugins are not retroactively reconnected.

Audio backend, sample rate and buffer size are startup settings and are read-only over the
API: they are reported by `/audio/backends` but cannot be changed while the stream runs.
`audio_output` (the output device) is the one audio setting that can change live.
MIDI bus binding changes run on the console thread and emit `status.changed`.

### Audio routing

| Method | Path | Request | `data` |
|---|---|---|---|
| PUT | `/api/v1/plugins/{id}/audio/output` | - | updated status |
| DELETE | `/api/v1/plugins/{id}/audio/output` | - | updated status |
| POST | `/api/v1/audio/links` | `{ "source": 1, "target": 2 }` | updated status |
| DELETE | `/api/v1/audio/links/{target}` | - | updated status |

A plugin has at most one audio input, but it can feed several targets and can be
connected to the audio output at the same time. Links run on the console thread.

### MIDI routing

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/plugins/{id}/midi` | - | `[{ "bus": "midi1", "device": "...", "channel": null, "note_min": null, "note_max": null, "transpose": null, "event_filter": "All" }]` |
| PUT | `/api/v1/plugins/{id}/midi/{bus}` | `{ "channel": 1, "note_min": 36, "note_max": 84, "event_filter": "all", "transpose": 0 }` (all optional) | `{ "status": ..., "warning": null }` |
| DELETE | `/api/v1/plugins/{id}/midi/{bus}?channel=` | - | updated status |

`event_filter` is `all`, `notes` (NOCC) or `cc`. Channels are 1..=16 and notes
0..=127. A `PUT` replaces the route with the same bus and channel. Omitting
`channel` on `DELETE` removes the all-channels route, not every route on the bus.

### Plugins

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/plugins/available?q=&favorite=` | query params | available plugin array |
| GET | `/api/v1/plugins/loaded` | - | loaded plugin array |
| POST | `/api/v1/plugins/load` | `{ "plugin_id": "...", "alias"?: "...", "auto_connect"?: false }` | `{ "plugin": <loaded plugin>, "auto_connect"?: { "lines": [...], "warnings": [...] } }` |
| DELETE | `/api/v1/plugins/{id}` | runtime instance id | `{ "id": number, "unloaded": true }` |
| PUT | `/api/v1/plugins/{id}/gain` | `{ "gain": 0.8 }` | updated loaded plugin |
| POST | `/api/v1/plugins/{id}/editor` | `{ "open": true }` | `{ "plugin": <loaded plugin>, "open": bool }` |

Available plugin item:

```json
{
  "plugin_id": "a1b2c3d4e5f60708",
  "name": "ZamComp",
  "format": "VST3",
  "bundle_name": "ZamComp",
  "class_id": null,
  "favorite": false
}
```

Loaded plugin item:

```json
{
  "id": 1,
  "plugin_id": "a1b2c3d4e5f60708",
  "name": "ZamComp",
  "alias": null,
  "format": "VST3",
  "gain": 1.0,
  "input_from": null,
  "audio_armed": true,
  "audio_output": "Audio device name",
  "midi_connections": [{
    "bus": "midi1",
    "device": "Arturia MK II",
    "channel": null,
    "note_min": null,
    "note_max": null,
    "transpose": null,
    "event_filter": "All"
  }]
}
```

Load behavior:
- Resolves `plugin_id` server-side via plugin index; client never sends filesystem path.
- `auto_connect` defaults to `false`: the plugin is loaded without audio or MIDI connections.
- With `auto_connect: true`, the plugin is armed on the current audio output and connected to
  the `midi1` virtual bus when that bus is bound to a real device. The response's
  `auto_connect.warnings` reports skipped or failed connections.
- The CLI equivalent is `plugin load <path> auto`.

### Transport

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/transport` | - | `{ "state": "Stopped", "bpm": 120, "time_signature_numerator": 4, "time_signature_denominator": 4, "position_beats": 0, "position_samples": 0 }` |
| POST | `/api/v1/transport/play` | - | updated transport |
| POST | `/api/v1/transport/pause` | - | updated transport |
| POST | `/api/v1/transport/stop` | - | updated transport |
| POST | `/api/v1/transport/bpm` | `{ "bpm": 140 }` | updated transport |
| POST | `/api/v1/transport/time` | `{ "numerator": 3, "denominator": 4 }` | updated transport |

The host transport drives synced plugins: VST3 plugins receive it as their
process-context transport (playing, tempo, position); VST2 graph plugins
also receive MIDI clock bytes (Start/Continue/Stop, 24 ppqn) (the VST3 host
drops realtime bytes, so VST3 relies on the context). Only plugins attached
to the audio graph receive transport — load with `plugin load <path> auto`
or connect audio first; a merely loaded plugin is never processed. Tempo
(20-300 BPM) and time signature (denominator 1, 2, 4, 8, 16 or 32) are set
from the console (`transport bpm <bpm>`, `transport time <n>/<d>`) or the
endpoints above; the web UI slider/combos cover 40-180 BPM and numerators
2-16 with denominators 2, 4, 8, 16. Changes emit
`transport.changed`; the position is also pushed periodically while playing.

### Engines (VNC)

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/vnc/ws` | WebSocket upgrade | Binary relay to the host VNC server at `127.0.0.1:<vnc_port>` (config `vnc_port`, default 5900); loopback only |

The Engines view shows the host desktop (including plugin editor windows)
in the browser via noVNC over this socket. spaph only relays bytes: it
never starts or configures the VNC server, and the VNC password is entered
in the view per session and never stored. `resizeSession` stays off in
the client so a tablet cannot reconfigure the host display.

### Presets

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/plugins/{id}/preset-files` | - | `{ "session": { "id": "...", "name": "..." } \| null, "library": [{ "id": "...", "name": "..." }] }` |
| POST | `/api/v1/plugins/{id}/preset-files` | `{ "name": "Bass - Deep" }` | `{ "preset": { "id": "...", "name": "..." } }` |
| POST | `/api/v1/plugins/{id}/preset-files/load` | `{ "preset_id": "..." }` | `{ "loaded": { "id": "...", "name": "..." }, "source": "session" \| "library" }` |

Library presets are saved in `preset_dirs[0]/<plugin-slug>-<plugin_id>/`, as `.fxp`
for VST2 and `.vstpreset` for VST3. Names are validated, and a duplicate name
returns `409` without overwriting anything. Opaque ids are resolved only inside
that plugin's folder.

Sessions stay self-contained: `session save` embeds a snapshot per plugin and
records the last applied preset name as a `# preset: <name>` comment. After a
session is loaded, `session` names that embedded snapshot (falling back to its
file stem when no comment was present), and its id can be passed to `/load` to
restore the snapshot, even after trying a library preset. The curated library is
never modified by `session save`.

### Favorites

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/favorites` | - | `[{ "plugin_id": "...", "name": "..." }, ...]` |
| POST | `/api/v1/favorites` | `{ "plugin_id": "..." }` | `{ "favorite": { "plugin_id": "..." } }` |
| DELETE | `/api/v1/favorites/{plugin_id}` | path param | `{ "plugin_id": "...", "removed": true }` |

Favorites are keyed by `plugin_id` (fallback to path+class_id for old entries). Stored in `state/plugin-favorites.json`.

### Events

| Method | Path | Notes |
|---|---|---|
| GET | `/api/v1/events` | WebSocket upgrade, broadcasts event messages |

Current events: `plugin.loaded`, `plugin.unloaded`, `plugin.changed`, `defaults.changed`,
`status.changed` (full status snapshot after any state mutation), `transport.changed`
(updated host transport snapshot), and `meters`
(level readings keyed by plugin id, pushed at ~20 Hz while a client is connected):

```json
{ "type": "meters", "data": { "1": { "rms": 0.12, "peak": 0.31, "clip": false } } }
```

`rms` and `peak` are linear levels, with VU-style RMS integration, peak hold/release
and a ~2 s clip latch computed in the audio thread. The UI can therefore read at a low
rate without missing transients.

## CORS

CORS is same-origin only: an `Origin` is echoed only when its host matches the
request `Host`; `Access-Control-Allow-Origin: *` is not used. The API is meant to be
opened from the served web client on the same host and port.

## Out of scope / caveats

- Scanning runs via `POST /plugins/scan` (web) or CLI (`plugin scan`); both rebuild the same plugin index.
- Plain HTTP on the LAN exposes the session cookie to network sniffers; use TLS or a
  trusted network for remote access.
- No real-time device/favorites/scan change events beyond current events.
- `/api/v1/command` is not part of this client MVP contract.
- Command output capture is not implemented for generic command execution.
