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

## Ownership

| Fact | Owner |
|---|---|
| Plugin instances, aliases, pool/armed state, audio links | `spaph-app` (`PluginManager`) |
| Sessions, scenes, rigs, scripts, presets | `spaph-app` |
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
