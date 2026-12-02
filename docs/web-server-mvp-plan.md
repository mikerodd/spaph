# Web Server MVP Plan (spaph)

## Goal
In-process HTTP + WebSocket server (feature-gated `web`) exposing typed endpoints for the iPad UI. No web client in this phase.

## Config additions (`config/spaph.json`)
```json
"web_dir": null,
"defaults": {
  "midi_input": null,
  "audio_output": null
}
```
`web_dir` is relative to the config file; `null` uses `<exe>/web`.
Defaults are persisted and updated via the API.

## Auto-connect on load (done)
After a plugin loads, if defaults are set and present:
- `midi connect <port> <plugin>` (all channels)
- `audio connect <plugin> <device>`
Skip gracefully with a warning if a device is missing.

## HTTP server (in-process, feature-gated `web`)
- Bind `0.0.0.0:<port>` (configurable, default 8080).
- Shared state: `Arc<Mutex<PluginManager>>`, plus audio/MIDI handles and config.
- CORS enabled for local dev (frontend served separately).

## Endpoints

### Plugins
- `GET /api/plugins/available?q=&favorite=` → scanned index (with `favorite` flag)
- `GET /api/plugins/loaded` → loaded instances
- `POST /api/plugins/load` → `{ "query", "alias"? }`
- `DELETE /api/plugins/{id}` → unload

### Favorites
- `GET /api/favorites`
- `POST /api/favorites` → `{ "path", "class_id"? }`
- `DELETE /api/favorites` → `{ "path", "class_id"? }`

### Defaults / devices
- `GET /api/midi/inputs`
- `GET /api/audio/outputs`
- `GET /api/defaults`
- `PUT /api/defaults` → `{ "midi_input", "audio_output" }`

### Generic (power user)
- `POST /api/command` → `{ "command" }` returns `{ "ok", "output" }`

## Events (WebSocket `/api/events`)
Push on: plugin loaded/unloaded, scan complete, defaults changed, device list changed.

## Implementation order
1. Config `defaults` + auto-connect on load (CLI side) — DONE
2. HTTP server scaffold + shared state wiring
3. Typed endpoints above
4. WebSocket events
5. Generic command endpoint
