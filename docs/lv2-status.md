# LV2 Support — Status

Last updated: 2026-12-01

## Branch
- `lv2` (main is at `67f991c`).
- No commits made since branch move; all LV2 work is uncommitted.

## Build
- Rust 1.95+ (tested with 1.97.1).
- Linux deps: `liblilv-dev`, `lv2-dev`, `libsuil-dev`, `libpipewire-0.3-dev` + `clang` (optional, native PipeWire).
- Build: `cargo build --features lv2` (or `--features spaph-audio/pipewire,lv2`).
- Multiarch clang may need: `BINDGEN_EXTRA_CLANG_ARGS="-I/usr/include/x86_64-linux-gnu"`.
- Helper script: `scripts/build-pipewire.sh`.

## Done — Phase 1 (audio + MIDI + control params)
- LV2 audio in/out, atom-sequence MIDI input, control-port params.
- Working plugins: reasonablesynth, Yoshimi, Surge XT, a-comp, MVerb.
- Crash fixes: CString lifetime, 8-byte atom buffer alignment, 512→1024 frame buffer resize, percent-encoded bundle URIs.
- No debug `eprintln!` traces in binaries.

## Done — P1 UI (display only)
- Standard embedded X11 UIs via suil (Surge XT) — `plugin show`/`plugin hide`.
- KXStudio external-ui (Yoshimi) — `plugin show`/`plugin hide`.
- Wired into existing `EditorSession`/`pump_editors` mechanism.

## Done — P2/P3 (parameter sync)
- UI→host: write callback queues param writes, applied in `process()`.
- Host→UI: `set_param` notifies suil UI via `suil_instance_port_event`.

## Done — Phase A (state save/load)
- `save_state`/`load_state` via `lilv_state` (Turtle text format).
- `plugin preset save/load` works for LV2 (unified with VST).
- Test: `save_load_state_roundtrip_yoshimi` in `crates/spaph-lv2/src/lib.rs`.

## Not done
- Phase B: patch/state extension for full parameter discovery (Surge has dozens of params beyond 3 control ports).
- State port-value capture (control ports not saved in state).
- Multi-toolkit UIs (GTK/Qt), Wayland-native.
- External-ui reverse notification (host→UI).
- No commits made.

## Next planned work
- Phase B: discover `patch:writable`/`patch:readable` parameters, map URIs to indices, send `patch:Set` on atom ports, read replies. Scope B1–B4 (discovery + set + async update, no sync Get) proposed.
- Then: commit when user authorizes.
