# 0001: spaph-app owns the plugin core

- Status: accepted
- Date: 2026-12-23
- Release: v0.14.0

## Context

The target architecture originally kept `spaph-core` as a separate engine crate
for `PluginManager`, plugin instances, pool/armed state and authoritative audio
links. During the v0.14.0 work, `spaph-core` was folded into `spaph-app` instead.

## Decision

`spaph-app` is currently the application layer **and** the plugin model/core.
`PluginManager` and its state live in `crates/spaph-app/src/plugins/`.

## Consequences

- The layering direction stays correct: engines do not depend on the app or on
  interfaces.
- `spaph-app` depends directly on the concrete VST2/VST3 hosts.
- A future `PluginFactoryProvider` port can restore testability without moving
  `PluginManager` again.
- Reintroducing `spaph-core` remains possible if the plugin model needs to be
  reused independently of application use cases.
