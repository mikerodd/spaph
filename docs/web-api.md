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
| GET | `/api/v1/scenes` | - | `[{ "id": "...", "name": "...", "description": null, "sessions": [{ "id": "...", "name": "...", "exists": true }], "error": null }]` |
| GET | `/api/v1/scenes/{id}` | - | one scene object |

Scripts come from `script_dirs`; scenes come from `scene_dirs` and match
`*.scene.json`. IDs are opaque; filesystem paths are not returned.

### Status and performance

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/status` | - | active rig/scene/session, audio output, MIDI bindings |
| GET | `/api/v1/sessions` | - | session catalog with `scenes`, `loadable`, `reason` |
| POST | `/api/v1/sessions/{id}/load` | - | updated status |
| POST | `/api/v1/rigs/{id}/apply` | - | updated status |
| POST | `/api/v1/scenes/{id}/start` | - | updated status |
| POST | `/api/v1/scenes/end` | - | updated status |

A session outside the active scene is listed with `loadable:false` and loading it returns `409`.
A rig script runs normally; if it fails, the rig snapshot (MIDI bindings, audio output,
master gain, transpose) is restored before the error is returned.

### Devices / defaults

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/midi/inputs` | - | `["MIDI port", ...]` |
| GET | `/api/v1/audio/outputs` | - | `["Audio device", ...]` |
| GET | `/api/v1/defaults` | - | `{ "midi_input": string|null, "audio_output": string|null }` |
| PUT | `/api/v1/defaults` | `{ "midi_input": string|null, "audio_output": string|null }` | same defaults object |

Defaults constraints:
- Only `midi_input` and `audio_output` are accepted (unknown fields rejected).
- `midi_input` is a MIDI port name. MIDI channel is assumed **all** for now.
- Defaults apply on next plugin load; existing loaded plugins are not retroactively reconnected.

### Plugins

| Method | Path | Request | `data` |
|---|---|---|---|
| GET | `/api/v1/plugins/available?q=&favorite=` | query params | available plugin array |
| GET | `/api/v1/plugins/loaded` | - | loaded plugin array |
| POST | `/api/v1/plugins/load` | `{ "plugin_id": "...", "alias"?: "..." }` | `{ "plugin": <loaded plugin> }` |
| DELETE | `/api/v1/plugins/{id}` | runtime instance id | `{ "id": number, "unloaded": true }` |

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
- Uses existing load path and auto-connects configured defaults.
- If defaults are missing, load may succeed but `audio_armed`/connections reflect disconnected state.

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

Current events: `plugin.loaded`, `plugin.unloaded`, `defaults.changed`,
`status.changed` (full status snapshot after any state mutation).

## CORS

CORS is same-origin only: an `Origin` is echoed only when its host matches the
request `Host`; `Access-Control-Allow-Origin: *` is not used. The API is meant to be
opened from the served web client on the same host and port.

## Out of scope / caveats

- No scan endpoint; scanning is performed by CLI (`plugin scan`).
- Plain HTTP on the LAN exposes the session cookie to network sniffers; use TLS or a
  trusted network for remote access.
- No real-time device/favorites/scan change events beyond current events.
- `/api/v1/command` is not part of this client MVP contract.
- Command output capture is not implemented for generic command execution.
