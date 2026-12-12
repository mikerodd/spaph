---
title: spaph
description: Simple Portable Audio Plugins Host
layout: default
---

# spaph — Simple Portable Audio Plugins Host

spaph (Simple Portable Audio Plugin Host) is an audio plugin host dedicated to live music
and rehearsals, allowing you to run a headless computer controllable from a tablet.

To achieve this, the plugin container is separated from the graphical interface. All
actions (loading a plugin, connecting it to MIDI, etc.) can be executed:

- on the container locally, via a command line
- through an OSC (Open Sound Control) call
- via a web API and a dedicated graphical interface

Plugin parameters can be saved, as well as the container state (which plugins are loaded,
what their connections are, etc.). All these actions can be grouped into configurable
scripts, allowing you to save sessions and chain them together.

spaph is a small personal project, developed with the help of AI, but it is now stable
enough to consider using it in rehearsals (avoid concerts for the moment though ;-) ).
It is developed in Rust.

## Downloads

Pre-built packages are published on the
[Releases](https://github.com/mikerodd/spaph/releases) page (Linux, Linux PipeWire,
Linux ARM64, Windows).

## Documentation

- [Commands reference](https://github.com/mikerodd/spaph/blob/main/docs/commands.md)
- [Web API](https://github.com/mikerodd/spaph/blob/main/docs/web-api.md)
- [Scripts](https://github.com/mikerodd/spaph/blob/main/docs/scripts.md)
- [Rust API documentation]({{ '/rustdoc/' | relative_url }})

## Build from source

Web UI support is an optional feature:

```sh
cargo build --release --features web
```

See the [README](https://github.com/mikerodd/spaph/blob/main/README.md) for full build
instructions.