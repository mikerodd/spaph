# spaph first steps

This guide takes you from an empty folder to a first plugin loaded from the
web UI in auto-connect mode: bound to your keyboard on `midi1` and audible on
your selected audio output. It assumes the host computer is where spaph runs
and the UI is driven from a browser (tablet or desktop) on the same network.

## 1. Install spaph

Get a packaged build (zip) from the project's GitHub Actions artifacts or
Releases page — `spaph-windows-x86_64.zip` on Windows,
`spaph-linux-x86_64.zip` / `spaph-linux-x86_64-pipewire.zip` /
`spaph-linux-aarch64.zip` on Linux — and unzip it anywhere writable (spaph
writes state next to its config; the zip unpacks to a `spaph-…` folder).
Inside you get:

```text
start.bat / start.sh     launcher (web UI on, port 8090)
spaph / spaph.exe       the host
config/spaph.json        starter configuration (edit in step 2)
web/                     web client files (don't edit)
```

To build from source instead, follow [COMPILING.md](COMPILING.md)
(prerequisites, build variants including Windows ASIO, and how to assemble
the folder layout above).

## 2. Configure plugin folders

Edit `config/spaph.json` next to the executable (spaph looks there first,
then in `./config/spaph.json`; `--config <file>` overrides). The packaged
zip already contains a starter file — the only edit you normally need is
`plugin_dirs`, the folders scanned for VST2/VST3 plugins:

```json
{
  "plugin_dirs": [
    "C:/Program Files/Common Files/VST3",
    "C:/Program Files/VSTPlugins"
  ]
}
```

```json
{
  "plugin_dirs": [
    "/usr/lib/vst3",
    "/usr/lib/vst",
    "~/.vst3"
  ]
}
```

- Use forward slashes in Windows paths, or escape backslashes (`\\`).
  A leading `~` expands to your home directory.
- Every field is optional; unknown keys are an error. The samples in
  `config/spaph.windows.json` and `config/spaph.linux.json` show all fields.
- Worth knowing in `spaph.json`: `audio.sample_rate` / `audio.buffer_size` /
  `audio.backend` are startup settings (restart to change);
  `midi.virtual_count` sets how many virtual buses exist (`midi1`..`midiN`,
  default 1); `preset_dirs` (default `["presets"]`), `script_dirs` and
  `scene_dirs` locate saved presets, scripts and scenes relative to the
  working directory (the folder the launcher `cd`s into).
- `config/` and the generated `state/` folder (plugin index, favorites,
  session token) must stay writable, and `web/` must sit next to the
  executable (override with `SPAPH_WEB_DIR` or `web_dir`).

## 3. First launch and plugin scan

Start the host with the launcher — `start.bat` (Windows) or `start.sh`
(Linux) — which enables the web UI on port 8090 with info logging, or run it
directly:

```sh
spaph --web --web-port 8090
```

At the `spaph>` prompt, scan your plugin folders:

```
plugin scan
```

This rebuilds `state/plugin-index.json` from `plugin_dirs`. Re-run it after
installing a plugin or editing `plugin_dirs`. Fix the paths and re-scan if
it reports finding fewer plugins than expected — the scan trusts the
spellings in `spaph.json` (including case). The same index feeds
`plugin list avail` in the console and the web UI's plugin list.

## 4. Open the web UI and pair

On startup with `--web`, the console prints a line like:

```text
web: http://192.168.1.20:8090  pairing code: 123456
```
<img width="955" height="448" alt="Capture d’écran du 2026-12-27 14-26-18" src="https://github.com/user-attachments/assets/4d76eda7-147d-47fa-ada5-2ffd062e40aa" />



Open that URL in the browser and enter the 6-digit code. The code is valid
for the whole run; the browser then keeps a long-lived cookie (one year), so
you pair once per browser. The UI opens on the **Host** view; the
**Parameters** tab handles devices, **Plugins** the loaded stack.

## 5. Bind devices in Parameters

<img width="956" height="873" alt="Capture d’écran du 2026-12-26 22-58-21" src="https://github.com/user-attachments/assets/1c62e496-ec6b-4a5b-97c4-bd159e2db902" />


In the **Parameters** tab:

1. **Audio device** — pick your output (interface, speakers…). The choice
   applies live and is saved as the default output for auto-connects.
   “(none)” means the system default device.
2. **MIDI routing** — set `midi1` to your keyboard/controller. The green dot
   shows the bus is bound. Use **Refresh devices** (top of the tab) if a
   device is missing; devices are re-read when you press it.
3. Backend, sample rate and buffer size shown here are startup settings
   from `spaph.json`; only the audio device changes live.

Binding `midi1` is a prerequisite for auto-connect (next step). The binding
is rig-level state: save it into a rig with **Save rig…** in the same tab so
you can reapply it later with **Load rig…**.

## 6. Load your first plugin (auto mode)

<img width="955" height="917" alt="Capture d’écran du 2026-12-27 14-30-33" src="https://github.com/user-attachments/assets/19db8ec9-5d2f-4fe5-b378-dd53a1f4ae19" />

1. Open the **Plugins** tab and tap **Add plugin…**.
2. Search by name. Entries show their format (`VST2`/`VST3`) — note
   that the VST2 and VST3 builds of the same plugin are *different* entries
   with separate preset libraries; load the variant whose presets/settings
   you intend to use.
3. Tick **Auto-connect**. It stays greyed out until `midi1` is bound
   (step 5); the toggle is remembered in this browser.
4. Tap **Load**.

With auto-connect on, spaph connects the fresh plugin to `midi1` (all
channels/events) and to the current audio output, and arms it — no manual
MIDI/audio wiring. The plugin's editor window opens on the host desktop.
Success is confirmed in the footer band (“loaded and auto-connected”); there
you'll also see warnings if e.g. `midi1` was unbound or the plugin ended up
not armed (“Check audio output”).

Without auto-connect, the plugin loads unconnected: tap its card zones in
the Plugins tab (left = MIDI settings, right = audio output) to wire it by
hand. The console equivalent of the whole flow is
`plugin load <path> auto`.

## 7. Check it sounds

Play your keyboard. On the plugin card, the MIDI-in side should show the
bound bus and the audio side should show the output device. If it's silent:

- **Auto-connect was greyed out** — bind `midi1` in Parameters first, then
  load again (or wire MIDI afterwards from the card).
- **“not armed” warning** — no audio output was selected/available; pick one
  in Parameters → Audio device, then connect from the card's audio (right)
  zone.
- **No plugins listed** — run `plugin scan` in the console and check the
  `plugin_dirs` spellings in `spaph.json`; after editing the file, restart
  spaph, then scan again (the running host keeps the startup config).
- **Still stuck** — relaunch with `--log-level debug`; preset loading and
  device changes are traced on the console.

## Where to next

- `docs/commands.md` — the full console/script command reference.
- Save what works: from the console, `session save <name>` captures plugins,
  connections and states; group sessions into scenes for gigs.
- In the UI, star plugins (★) to mark favorites, and capture sounds from a
  plugin's preset sheet — each variant (e.g. VST2 vs VST3) keeps its own
  preset library under `presets/<plugin>-<id>/`.
