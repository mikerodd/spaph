# spaph architecture

This is the working architecture contract. It is enforced by
`cargo run -p xtask -- check-arch` in CI.

## Layers

```
Engine crates
  spaph-types, spaph-plugin, spaph-midi, spaph-midi-router,
  spaph-backing, spaph-audio, spaph-config
        │
        ▼
Application layer
  spaph-app: use cases, DTOs, structured errors, plugin model/state
        │
        ├──────────────┬──────────────┐
        ▼              ▼              ▼
  spaph-cli       spaph-web       spaph-osc transport
  console/scripts  HTTP/JSON/WS    command/feedback
```

`spaph-core` was folded into `spaph-app` (see
`docs/adr/0001-spaph-app-owns-plugin-core.md`).

## Dependency rules

- Engine crates never depend on `spaph-app`, `spaph-web` or `spaph-cli`.
- `spaph-app` may depend on engine crates. It must not depend on
  `spaph-cli`, `spaph-web`, `axum`, `tokio`, `tower-http`, `rustyline` or
  `clap`.
- `spaph-web` may depend on `spaph-app` and shared type crates plus its
  transport stack (`axum`, `tokio`, `tower-http`, `serde`). It must not depend
  on `spaph-cli` or directly on engine crates.
- `spaph-cli` wires the adapters together. Transport dependencies such as
  `axum` stay in `spaph-web`.

## Adapter rules

- The web adapter calls the `spaph-app` façade, never `spaph-audio`,
  `spaph-midi`, `spaph-midi-router`, format hosts or `spaph-config` directly.
- Operations that need plugin/editor ownership run through the
  `spaph_web::WebConsole` port, implemented by `spaph-cli` on the console
  thread.
- WebSocket events are produced only by `spaph-web/src/events.rs`.
- The application layer does not print. Adapters format output.

## Web UI views

The web client is one shell page (`crates/spaph-web/assets/index.html` +
`shell.js`) with switchable views (Host management, Gig, Engines): a view
is an `x-show` section plus a `view` state value (URL param / localStorage),
sharing pairing, the event WebSocket, the footer and the catalogs loaded
once by `refreshAll()`. Views are presentation over the `spaph-app`
façade; they add no server routing of their own.

- A view that needs new host capability adds an isolated module and routes
  in `spaph-web` (track-sheet rendering in `gig.rs` is the precedent) and
  calls the façade or the `WebConsole` port — never an engine crate
  directly (enforced by the rules above).
- User feedback goes through the shared footer message band (`notify()`
  in `shell.js`); views do not render their own status/message areas
  (modal-local form errors are the exception).
- The single-file frontend is accepted debt for now; split into per-view
  Alpine components / lazy scripts when another view makes the monolith
  painful. See `docs/adr/0002-web-ui-views.md`.
- The Engines view proxies a WebSocket to the host's existing VNC server.
  The proxy dials `127.0.0.1` only — `check-arch` rejects any
  `TcpStream::connect` in `spaph-web` without a loopback literal. spaph
  never starts or configures the VNC server, the VNC password is entered
  per session and never stored by spaph, and the remote session is never
  resized (`resizeSession: false`): a tablet must not reconfigure the
  host display mid-gig.

## Ownership

| Fact | Owner |
|---|---|
| Plugin instances, aliases, pool/armed state, audio links | `spaph-app` (`PluginManager`) |
| Sessions, scenes (incl. setlist entries and sheet references), rigs, scripts, presets | `spaph-app` |
| Track-sheet rendering (Gig view), VNC connection proxy (Engines view) | `spaph-web` |
| Audio device/backend/stream, graph snapshot | `spaph-audio` |
| MIDI buses, bindings, routes, worker handles | `spaph-midi-router` |
| Configuration and script syntax | `spaph-config` |
| Console thread, editor windows, script execution, OSC glue | `spaph-cli` |
| HTTP/JSON/WS, auth, web events, static client | `spaph-web` |

## Accepted decisions

- Application errors cross the façade as `spaph_app::AppError`.
- Web events are centralized in `spaph-web/src/events.rs` for now; a
  `spaph-app`-owned domain event enum remains a future option.
- Process-global state is still used. Injecting an `AppContext` is a deferred
  testability improvement.
