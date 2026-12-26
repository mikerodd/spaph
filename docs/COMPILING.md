# Compiling spaph

How to build spaph from source. For a ready-made binary and the first-run
walkthrough, see [first_steps.md](first_steps.md).

## Requirements

- **Rust** — install via [rustup](https://rustup.rs). The workspace uses
  edition 2024 (Rust 1.93+). CI pins toolchain **1.97.1** with the `rustfmt`
  and `clippy` components so local and CI lints match:
  `rustup toolchain install 1.97.1` (optional but recommended).
- **Submodules** — the VST2 SDK headers under `third_party/` are a git
  submodule; clone recursively or fetch it afterwards:

  ```sh
  git clone --recursive https://github.com/mikerodd/spaph.git
  # or, in an existing checkout:
  git submodule update --init --recursive
  ```

- **Platform libraries**

  | Platform | Required | Optional |
  |---|---|---|
  | Linux (ALSA/PulseAudio) | `libasound2-dev`, `libxcb1-dev`, `libx11-dev`, `pkg-config` | `libjack-jackd2-dev` (JACK backend) |
  | Linux (native PipeWire) | above, plus `libpipewire-0.3-dev`, `clang`, `libxcb-util-dev` | — |
  | Windows | — (WASAPI is built in) | Steinberg ASIO SDK for the ASIO backend (below) |
  | macOS | — | not supported yet (CoreAudio is future work) |

  On Debian/Ubuntu:

  ```sh
  sudo apt-get install libasound2-dev libjack-jackd2-dev libxcb1-dev \
      libx11-dev libxcb-util-dev pkg-config
  # native PipeWire backend only:
  sudo apt-get install libpipewire-0.3-dev clang
  ```

## Build

The web UI is an optional feature (`web`); without it you get the
console/OSC host only. The standard build enables it:

```sh
cargo build --release --features web
```

Variants:

```sh
# Linux with the native PipeWire backend (needs libpipewire-0.3-dev + clang):
cargo build --release --features web,spaph-audio/pipewire

# Linux ARM64 (on an ARM64 host/runner):
cargo build --release --target aarch64-unknown-linux-gnu --features web,spaph-audio/pipewire
```

Windows with ASIO (WASAPI is the default and needs nothing extra):

```powershell
# 1. Download the Steinberg ASIO SDK 2.3.3 and unpack it, e.g. to C:\asio-sdk\ASIOSDK
# 2. Point CPAL_ASIO_DIR at the unpacked SDK root, then build:
$env:CPAL_ASIO_DIR = "C:\asio-sdk\ASIOSDK"
cargo build --release --features web,spaph-audio/asio
```

The binary lands in `target/release/spaph` (`spaph.exe` on Windows), or
`target/<triple>/release/` when `--target` is given.

## Assemble a portable folder

Copy the binary, the web client, a sample config and the launcher into one
folder — the same layout the CI packages:

```text
start.sh / start.bat     launcher from packaging/
spaph / spaph.exe        your build
config/spaph.json        from config/spaph.linux.json or spaph.windows.json
web/                     crates/spaph-web/assets/
```

```sh
mkdir -p dist/spaph/config
cp target/release/spaph dist/spaph/
cp -R crates/spaph-web/assets dist/spaph/web
cp config/spaph.linux.json dist/spaph/config/spaph.json   # or spaph.windows.json
cp packaging/linux/start.sh dist/spaph/                   # or packaging/windows/start.bat
```

The launchers `cd` to their own directory and start spaph with
`--log-level info --web --web-port 8090` (override with `SPAPH_LOG_LEVEL` /
`SPAPH_WEB_PORT`; on Linux-PipeWire also `SPAPH_AUDIO_BACKEND`). Then work
through [first_steps.md](first_steps.md) from step 2 (configuration).

## Verify the build

Run the same checks CI runs before submitting changes:

```sh
cargo test --workspace
cargo test -p spaph-cli --features web
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --features spaph-cli/web -- -D warnings
cargo run -p xtask -- check-arch
```

Notes:

- Web API tests spawn the real binary on loopback ports; make sure no other
  spaph instance holds them while testing.
- A plugin can crash the host *while loading*. To test one in isolation:
  `spaph --probe "path\to\plugin.vst3"` runs it in a child process and
  reports the exit/exception code (see `README.md`).
