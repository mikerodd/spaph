# On-the-fly Arturia preset loading (Phase 1 plan)

Status: planned, not implemented. See conversation history for context.

## Goal

Headless Windows miniPC running spaph, managed via OSC (and a separate web frontend).
Instead of batch-converting Arturia's thousands of factory presets to `.vstpreset`,
spaph reads Arturia's raw preset files and the `db.db3` browser database, and
converts/wraps them on demand, caching the result.

## Why not batch convert

- 14,232 factory presets across ~50 instruments; ~800 MB of raw state.
- On-the-fly keeps a single source of truth (Arturia's files + DB) and avoids a
  large, stale conversion step. Cache makes repeat loads instant.

## Arturia data layout (observed)

- DB: SQLite, default `C:/ProgramData/Arturia/Database/db.db3` (14 MB).
- Presets: raw component state files (boost::serialization archive), no extension,
  under `C:/ProgramData/Arturia/Presets/<Instrument>/<...>/<PresetName>`.
- `Preset_Id` maps `name` -> `file_path`, plus `instrument_key`, `type_v2`,
  `subtype_v2`, `sound_designer`, `pack`, `rating`, `favorite`, `hide_in_browser`,
  `instrument_version`.
- All factory presets (packs have `factory=1`); `hide_in_browser=0` in the
  shipped DB.

## High-level design

- New crate `crates/spaph-arturia` (DB access + wrapping + cache). Depends on
  `rusqlite` (bundled feature) — first build needs network.
- CLI commands in spaph-cli delegate to it.
- VST3 only: Arturia raw state is VST3 component state. VST2 is out of scope.

## Config (`spaph.json`)

```json
"arturia": {
  "db": "C:/ProgramData/Arturia/Database/db.db3",
  "presets_root": "C:/ProgramData/Arturia/Presets",
  "cache_dir": "C:/ProgramData/spaph/cache/arturia"
}
```

All optional, with sensible Windows defaults.

## Commands

- `plugin preset arturia list <plugin_id>` — all presets for the plugin's instrument.
- `plugin preset arturia list <plugin_id> <type>` — shorthand type filter.
- `plugin preset arturia list <plugin_id> [--type T] [--subtype S] [--designer D] [--search text] [--offset N] [--limit N]`.
- `plugin preset arturia load <plugin_id> <name-or-index>` — wrap + load + cache.
- `plugin preset arturia dump <plugin_id> <out.json> [filters...]` — write filtered
  list as JSON (for remote frontends).
- `plugin preset arturia cache clear`.

Output of `list`: `  [i] Name  (Type / Subtype)  designer`, plus a count/offset line.

## DB access

- Open read-only.
- Join `Preset_Id` with `Instruments`, `Types_V2`, `Subtypes_V2`,
  `Sound_Designers`, `Packs`.
- Filter by instrument (case-insensitive match between plugin name and
  `Instruments.name`, with `--instrument` override), type, subtype, designer,
  search text, hide flag.
- Rewrite `file_path` under `presets_root` (strip up to `Presets/`).

## On-the-fly load

1. Resolve preset -> raw file path (DB; error if no DB).
2. Rewrite path under `presets_root`.
3. Read raw bytes. If they start with `VST3` magic, treat as already a container.
4. Else wrap: `build(plugin_uid, raw_bytes, None)` -> `.vstpreset` bytes.
5. Use cache if present and newer than the raw file; otherwise write cache
   (temp + rename).
6. Load from the cache path via `load_vstpreset`.
7. Print `loaded preset '<name>' for plugin <id>`.

## 2-way OSC

OSC is UDP, so request/response needs a reply channel:

- Capture the sender address from `recv_from` (currently discarded) and reply to it.
- Small results (load success, errors, counts): one OSC message to the sender,
  e.g. `/spaph/result <status> <text>`.
- Large results (preset lists): paginate with `--offset`/`--limit` so each reply
  fits in one UDP packet. Default page size 50.
- For bulk data to remote frontends, prefer `dump` (writes JSON, replies with
  path) over streaming 14k entries over OSC.

## Tests

- Unit: DB query with in-memory SQLite (skip if `presets/db.db3` absent).
- Unit: path rewriting, cache hit/miss.
- Integration: wrap `presets/Granurhodes` with a test class id, parse back, assert
  the `Comp` chunk equals the input.
- Script test: `plugin preset arturia load 99 foo` reports "not found" without
  panic.

## CI

- Build `spaph-arturia` in Windows and Linux jobs.
- No heavy deps beyond `rusqlite` (bundled).

## Open questions

1. Plugin name matching: DB `Instruments.name` ("DX7 V", "Jup-8") vs VST3 plugin
   name. Verify on Windows; `--instrument` override as fallback.
2. VST2: out of scope (raw state is VST3 component state). Confirm.
3. Cache invalidation: by raw file mtime. OK?
4. 2-way OSC reply address: capture sender (recommended) vs configured
   `osc.reply_to`. Recommend sender capture with optional override.
5. Pagination default: 50.
6. Should `list` print to stdout when invoked via OSC? Yes, plus OSC reply.

## Web server

Disconnected from spaph (Python, possibly remote). Step 1 uses OSC for actions
and `dump` for bulk data. A web server inside spaph is deferred.
