# 0002: Web UI views live in one shell page; view backends are additive

- Status: accepted
- Date: 2026-12-25
- Release: v0.14.0

## Context

The web UI started as a single management page (Parameters / Plugins /
Session / Scene tabs). A performance-oriented Gig view was added (scene
list → setlist → track sheet, rendering standalone track JSON sheets), and
an Engines view is planned (the host PC's desktop — including plugin
editor windows — shown on a tablet via noVNC over a WebSocket proxy).
Without a recorded model, each new view risks growing its own page,
routing, auth flow or relay behaviour.

## Decision

- **One shell page.** Views are `x-show` sections of
  `crates/spaph-web/assets/index.html` switched by a `view` state value in
  `shell.js` (URL param / localStorage). Pairing, the event WebSocket,
  the footer and catalog loading are shared; there is no per-view routing
  on the server.
- **Additive backends.** A view needing new host capability adds an
  isolated module and routes in `spaph-web` (track-sheet rendering in
  `gig.rs`; the Engines VNC proxy), calling the `spaph-app` façade or the
  `WebConsole` port. Views must not pull engine crates into `spaph-web`;
  the existing `check-arch` dependency and source rules enforce this.
- **VNC is proxy-only, loopback-only.** spaph connects to the host's
  pre-existing VNC server at `127.0.0.1:<vnc_port>` and never starts,
  stops or configures it. `check-arch` rejects any `TcpStream::connect`
  in `spaph-web` without a `127.0.0.1` literal, so the proxy cannot be
  turned into a relay to a configurable or LAN host. The VNC password is
  entered per session in the view and is never stored by spaph.
- **The remote session is never resized.** noVNC runs with
  `resizeSession: false` (client-side scaling only), so connecting or
  rotating a tablet cannot reconfigure the host display mid-gig.

## Consequences

- New views are cheap: markup + a state slice, plus an additive backend
  module only when the view needs a new host capability. Domain-model
  changes a view requires (e.g. scene setlist `entries`) live in
  `spaph-app` and may ripple into existing views; that is accepted and
  preferable to per-view copies of the model.
- The single-file frontend (`index.html` + `shell.js`) is accepted debt.
  Split into per-view Alpine components / lazily loaded scripts when a
  further view makes the monolith painful.
- The loopback invariant is mechanical (`cargo xtask check-arch`, run in
  CI), not convention-only. Other frontend conventions (no credential
  persistence, disconnecting the VNC session when leaving the view) are
  documented in `docs/architecture.md` but not machine-checked.

## Alternatives rejected

- **Separate HTML page per view**: duplicates pairing, event streaming
  and chrome, and forces full reloads on the tablet between views.
- **spaph-managed VNC server**: conflicts with the host's existing
  tvnserver (which must never be touched) and adds Windows service /
  permission surface for no benefit over proxying.
- **`resizeSession: true`**: lets a tablet change the host resolution on
  connect/rotate, moving editor windows mid-performance, and leaves the
  desktop at the tablet's size after disconnect.
