# spaph — agent notes

## Build & test

- Rust 1.93+, edition 2024. Workspace members: `crates/*` + `xtask`; `third_party` excluded.
- `cargo build --release --features web` (Linux). Windows ASIO: `--features web,spaph-audio/asio` + Steinberg SDK (`CPAL_ASIO_DIR`).
- `cargo test --workspace` (all crates). `cargo test -p spaph-cli --test osc` (OSC integration, needs no audio device).
- `cargo test -p spaph-midi` — `list_input_ports_returns_within_bounded_time` guards the Windows hang regression.
- `cargo xtask check` — the CI gate locally (per-package `fmt --check`, `clippy -- -D warnings`, `check-arch`, workspace + web tests). Run it before committing; plain local clippy without `-D warnings` misses lint failures that only CI sees.
- CI: `.github/workflows/build.yml` (Linux, Linux-PipeWire, Windows-ASIO, Linux-ARM64). Windows job pins ASIO SDK 2.3.3 (commit 2afd6a2); branch copies may still use unpinned URL — verify before relying on branch CI.

## Layout

- `crates/spaph-cli` — binary + console/OSC entrypoints and adapters; `main.rs` is a thin entry point, the console lives in `app.rs`/`console.rs`.
- `crates/spaph-web` — axum HTTP/JSON/WS adapter, authentication, events and the static web client (`assets/`).
- `crates/spaph-config` — `spaph.json` parse + overrides; `resolve_script`/`resolve_backing_dir` (relative to config dir).
- `crates/spaph-app` — application layer: `PluginManager` (pool/armed/scene logic, aliases), sessions, scenes, rigs, scripts, presets and shared DTOs. `spaph-core` was folded into this crate.
- `crates/spaph-plugin` — `PluginInstance` trait. `crates/spaph-vst2`, `spaph-vst3` — format hosts.
- `crates/spaph-audio` — graph/attach/detach/links; features `asio`, `pipewire`.
- `crates/spaph-midi` — midir wrapper (enumerate/open ports, timeouts).
- `crates/spaph-midi-router` — virtual MIDI buses (`midi1`..), bus→port bindings, bus→plugin routes and their worker threads, filters/transpose, MIDI stats hooks. Sole owner of route state; `spaph-cli` calls `midi_router()`.
- `crates/spaph-backing`, `spaph-osc`, `spaph-types`.
- `third_party/` — vst, vst3-host (vendored), cpal. Do not edit unless fixing vendored code; vst3-host unload fix is upstream's responsibility.
- `config/`, `presets/`, `sessions/`, `scenes/`, `scripts/`, `packaging/`, `docs/`.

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
- Do not commit or push without explicit user go-ahead. Never touch VNC/tvnserver. Never echo credentials.
