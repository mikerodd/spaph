# spaph — agent notes
Last verified: 2026-12-30

## Build & test

- Rust 1.93+, edition 2024. Workspace members: `crates/*` + `xtask`; `third_party` excluded.
- `cargo build --release --features web` (Linux). Windows ASIO: `--features web,spaph-audio/asio` + Steinberg SDK (`CPAL_ASIO_DIR`).
- `cargo test --workspace` (all crates). `cargo test -p spaph-cli --test osc` (OSC integration, needs no audio device).
- `cargo test -p spaph-midi` — `list_input_ports_returns_within_bounded_time` guards the Windows hang regression.
- Known flake: `cargo test --workspace` can hang indefinitely at 100% CPU in the `spaph-vst3` test binary when TICK.vst3 is installed (`/usr/local/lib/vst3/TICK.vst3`): `tick_follows_host_transport_via_process_context` loads the real plugin and its processing intermittently never returns (observed once at 16+ min CPU; isolated runs pass 15/15 in <1s and full reruns in <5s). If a run stalls, kill the test binary and rerun — don't chase it as a regression first; `cargo xtask check` has not reproduced it.
- `cargo xtask check` — the CI gate locally (per-package `fmt --check`, `clippy -- -D warnings`, `check-arch`, workspace + web tests). Run it before committing; plain local clippy without `-D warnings` misses lint failures that only CI sees.
- CI: `.github/workflows/build.yml` (Linux, Linux-PipeWire, Windows-ASIO, Linux-ARM64). Windows job pins ASIO SDK 2.3.3 (commit 2afd6a2); branch copies may still use unpinned URL — verify before relying on branch CI.

## Layout

## Layout (non-obvious)
- `spaph-cli` — entry point thin; console logic in `app.rs`/`console.rs`
- `spaph-app` — PluginManager, sessions, scenes (spaph-core folded here)
- `spaph-midi-router` — sole owner of route state; cli calls `midi_router()`
- `third_party/` — vendored vst, vst3-host, cpal. Do not edit unless fixing vendored code. Vendored `vst3-host` is 0.13.1 + local patches in `module_loader/mod.rs` (retained factory reference + Linux lease retention — JUCE factories segfault on a second `setHostContext`/`GetPluginFactory` after destruction); re-check patches (`diff` vs pristine crate) before replacing the vendored tree on version bumps.


## Conventions & gotchas

- `main()` calls `set_current_dir(working_dir ?? exe_dir())`. So relative paths in scripts/sessions/scenes anchor to working dir, **not** the launch shell's cwd. `--working-dir` / config `working_dir` override; default exe dir. Do not re-introduce CWD-as-anchor fallbacks.
- Scene mode: `scene start` resolves manifest + its session entries relative to `manifest_dir` (internal). User-typed `session load <rel>` resolves against working dir only (no CONFIG_DIR or manifest-dir fallback). Allowed sessions checked by canonicalized path.
- Relative path args of operations executed inside a script resolve script-dir-first (existing candidate) else working dir (`resolve_op_path`; saves use script dir unconditionally). Config-declared dirs (`script_dirs`, `scene_dirs`, `preset_dirs`, `plugin_dirs`, `backing_dir`, startup `script`) share one resolver: relative paths anchor to the working dir only. Runtime `state/` likewise lives in the working dir.
- VST2 editor is created **lazily on first `plugin show`**, never at load (`crates/spaph-vst2/src/lib.rs` `EditorState`). Querying `effEditGetRect` at load crashes amsynth in `~Control` on teardown. Do not move the query back to load.
- VST2 `resume()`/`deactivate()` are state-machine guarded (`resumed` flag): `deactivate` sends `effMainsChanged(off)`; `Drop` suspends before `effClose`. Amsynth crashes if Close reaches a resumed plugin.
- `plugin unload all` in scene mode moves armed plugins to pool (does not drop). Non-scene mode drops all.
- Scripts use keyword modifiers (`as`, `auto`), never `--` flags. `plugin unload all` starts saved sessions.
- Spaph must not exit because a plugin fails; `report_crash` prints exception then terminates. Do not add `std::process::exit` on plugin errors.
- `persodoc/` is gitignored (patches, upstream, tests). `/patches/` gitignored.
- Web client served from `<exe>/web` (override `SPAPH_WEB_DIR` / `web_dir`).
- OSC `/spaph/command` runs on console thread; `quit` ignored over OSC; `midi listen` skipped in scripts/OSC.
- `midi list` enumeration runs in a worker thread with 2s timeout (WinMM/WinRT hang with zero ports) — keep that guard.
- Tests: `persodoc/tests/run-tests.sh` (13 cases, scene/session). Linux only; uses snd-virmidi for MIDI rig tests.
- Host transport (`transport play|pause|stop|bpm|time <n>/<d>`; REST `POST /transport/bpm|time`; engine in `spaph-audio`) reaches only graph-attached (armed/linked) plugins — load-only plugins are never processed. VST3 syncs via process context (playing/tempo/time signature/position/bar origin; signature denominator ∈ {1,2,4,8,16,32}; web UI combos subset 2–16 × {2,4,8,16}); MIDI clock bytes are effective only for VST2 (vendored host drops realtime bytes for VST3) and carry no time signature — VST2 ignores it. Fresh VST3 instances start stopped — tempo-synced plugins need `transport play`. Web transport sliders must shadow locally while dragging (`bpmPos` pattern): periodic `transport.changed` pushes snap bound values back mid-drag.
- Service VST3 editor run loops lock-free via `ControlLink::service_run_loop`, and skip servicing while the editor window is fully obscured (`window_occluded()`): JUCE callbacks block when obscured and, under the plugin lock, stall audio + console. `plugin hide` never stalls; occlusion must not either.
- Web entry documents are served `Cache-Control: no-cache` (iPad home-screen shortcuts otherwise pin a stale shell). Alpine `x-for` must not key by device name — PipeWire returns duplicates (`"unknown"` ×2), which breaks rendering; key by index.
- Web restart (`POST /api/v1/system/restart`, Parameters-tab button) exits with code 75 (`RESTART_EXIT_CODE` in `console.rs`); only the `packaging/*/start.{sh,bat}` launchers relaunch on 75 and set `SPAPH_SUPERVISED=1` — without it the endpoint returns 409 and the button is disabled. Keep the three in sync; never restart by looping `run_main` in-process (OnceLock state, one-shot tracing init, stdin is closed during cleanup).
- Shutdown must never join the stdin reader unbounded: closing fd 0 does not wake a thread blocked in rustyline's read, so web/OSC-initiated shutdown hung the full 6s timeout. `cleanup_connections` uses a 500ms bounded join (`join_bounded` in `console.rs`) and detaches the reader; typed `quit` was unaffected (reader already parked in the ack-wait).
- `cargo fmt --all` also reformats vendored `third_party/` (excluded from the workspace and carrying upstream fmt drift); xtask's per-package fmt is the gate — revert vendored fmt-only diffs instead of committing them.
- `plugin param list/get/set` (console): indices are **VST3 param IDs** (the bracketed hashes in `param list` output, e.g. `[1747334793]`), not 0..n positions, and values are **normalized 0..1** across each parameter's range. Read `param list` before setting; allow ~1 s after `set` before `get` (host flushes on next audio blocks).
- Bare-name console `plugin load <name>` currently fails with `unknown plugin format`: the console resolves the name against the working dir before the index lookup, so the loader path is extensionless and nonexistent (verified with stock MVerb too — not bundle-specific). Load by path (full or working-dir-relative); `plugin scan` indexing via `moduleinfo.json` works and `plugin list avail` finds entries.
- Do not commit or push without explicit user go-ahead. Never touch VNC/tvnserver. Never echo credentials.
