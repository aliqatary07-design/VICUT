# VICUT

A fast, lightweight, native video editor built with **Rust** and **GPUI**.

VICUT pairs a pure-Rust editing core with a native desktop app, a headless
CLI, and a self-contained media engine (probing, decoding, thumbnails,
waveforms, audio playback, and MP4 export via FFmpeg). No Electron, no
webview — just Rust.

[![License: PolyForm Noncommercial 1.0.0](https://img.shields.io/badge/License-PolyForm%20Noncommercial%201.0.0-blue?style=flat)](LICENSE)
[![Telegram](https://img.shields.io/badge/Telegram-VICUT_OFFICIAL-2AABEE?style=flat&logo=telegram&logoColor=white)](https://t.me/VICUT_OFFICIAL)

## Workspace

| Crate / app | What it is |
|---|---|
| `crates/core` (`vicut-core`) | Shared project model: tracks, clips, keyframes, time maps, transitions, captions, validation — pure data + rules, no I/O. |
| `crates/media` (`vicut-media`) | Media engine: ffprobe/ffmpeg discovery, probing, frame/audio decode, thumbnails, waveforms, preview compositing, and the MP4 export pipeline. 100% pure Rust; FFmpeg runs as a child process. |
| `crates/cli` (`vicut`) | Headless CLI: `validate`, `inspect`, `export` (real MP4), `render-plan`, and `edl` commands over `.vicut` project files. |
| `apps/desktop` (`vicut-desktop`) | Native GPUI editor: bin, timeline (drag/trim/snap), inspector, decoded multi-layer preview monitor, audio playback, and MP4 export. |
| `apps/web`, `apps/api` | Browser editor client and API service (secondary surfaces). |

## Build & run

Prerequisites: a Rust toolchain (`stable`), and FFmpeg available at runtime
(see below).

```sh
# Desktop app (Windows: use the MSVC toolchain; Linux/macOS: default)
cargo run -p vicut-desktop

# Headless CLI
cargo run -p vicut-cli -- --help
cargo run -p vicut-cli -- validate path/to/project.vicut
cargo run -p vicut-cli -- export path/to/project.vicut -o out.mp4

# Tests
cargo test -p vicut-core -p vicut-media -p vicut-cli -p vicut-desktop
```

On Windows, build with the MSVC target so `link.exe` is available:

```powershell
rustup default stable-x86_64-pc-windows-msvc
cargo build --release -p vicut-desktop
```

Prebuilt Windows binaries are produced by the
[Build Desktop](.github/workflows/build-desktop.yml) GitHub Actions workflow
on every push to `main` — download `vicut-desktop.exe` from the workflow
run's artifacts.

### FFmpeg at runtime

VICUT's media engine shells out to `ffmpeg`/`ffprobe`. Discovery order:
`$VICUT_FFMPEG` / `$VICUT_FFPROBE` environment variables → next to the
executable → `PATH` → dev fallback (`apps/web/node_modules/ffmpeg-static/`).
For a release build, simply place `ffmpeg.exe` next to `vicut-desktop.exe`
(or anywhere on `PATH`) and preview, thumbnails, waveforms, audio, and MP4
export all work.

## Community

Join the official VICUT community on Telegram:
[t.me/VICUT_OFFICIAL](https://t.me/VICUT_OFFICIAL) — project updates,
discussion, and support.

## License

VICUT is **source-available under the PolyForm Noncommercial License 1.0.0**
— see [LICENSE](LICENSE) (`Copyright 2026 Ali Qatary (VICUT)`). You may use,
study, modify, and share VICUT for any noncommercial purpose, including
personal, educational, research, and charitable use. Commercial use — selling
VICUT or using it in a commercial product or service — is not permitted
without a separate license from the licensor.
