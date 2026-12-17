<div align="center">
  <img src="brand/VICUT-Icon-White.svg" alt="VICUT Icon" width="96" height="96" />
  <h1>VICUT</h1>
  <p><strong>Native Rust Non-Linear Video Editor — Fast, GPU-Composited, MENA-First.</strong></p>
  <p>
    Built with pure <strong>Rust</strong>, <strong>GPUI 0.2.2</strong>, <strong>wgpu</strong>, <strong>Media Foundation</strong>, <strong>Symphonia</strong>, and <strong>cpal</strong>.<br />
    No Electron. No WebView. Zero web runtime overhead.
  </p>

  <p>
    <a href="https://github.com/aliqatary07-design/VICUT/actions/workflows/build-desktop.yml"><img src="https://github.com/aliqatary07-design/VICUT/actions/workflows/build-desktop.yml/badge.svg" alt="Build Desktop" /></a>
    <img src="https://img.shields.io/badge/Rust-2024%20Edition-09090B?style=flat&logo=rust&logoColor=white" alt="Rust 2024" />
    <img src="https://img.shields.io/badge/UI-GPUI%200.2.2-4F46E5?style=flat" alt="GPUI 0.2.2" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-PolyForm%20Noncommercial%201.0.0-F59E0B?style=flat" alt="License: PolyForm Noncommercial 1.0.0" /></a>
    <a href="https://t.me/VICUT_OFFICIAL"><img src="https://img.shields.io/badge/Telegram-VICUT__OFFICIAL-2AABEE?style=flat&logo=telegram&logoColor=white" alt="Telegram" /></a>
  </p>
</div>

---

## Key Capabilities

- **Native Decode & Hardware Encode (Windows):** Primary video decoding via Windows Media Foundation (`IMFSourceReader` + D3D11VA) with `symphonia` audio demuxing, plus `IMFSinkWriter` H.264 hardware encoder discovery (`NVENC` / `QSV` / `AMF` / Software) and MP4 output.
- **GPU Compositing & Color Pipeline (`vicut-gpu`):** `wgpu`/WGSL compositor parity-tested against a CPU reference oracle — layer transforms, drop shadows, blend modes, transitions, masks, chroma key, `.cube` 3D LUTs, tonal grading (`Exposure`, `Highlights`, `Shadows`, `Whites`, `Blacks`, `Vibrance`, `Tint`), and real-time RGB/Luma scopes.
- **Sample-Accurate Audio & DSP (`vicut-audio`):** Lock-free `cpal` output driven by an atomic `MasterClock`, 3-band biquad EQ, compressor + noise gate, sidechain ducking, equal-power fades, and live ITU-R BS.1770-4 LUFS loudness metering.
- **MENA-First Bilingual Experience (`vicut-text`):** Full English / Arabic (`EN` / `AR`) workspace with CLDR 6-form Arabic pluralization, contextual Arabic letter shaping + `Lam-Alef` ligatures + transparent harakat, and `SRT` / `VTT` / `ASS` subtitle round-trip.
- **Interchange & Portable Packaging (`vicut-export`):** Sequential `RenderQueue`, Final Cut Pro XML 1.10 (`FCPXML`), OpenTimelineIO (`.otio`), and self-contained `.vicutpack` project bundles.
- **Direct-Manipulation Desktop Editor (`apps/desktop`):** Launcher home screen, drag-to-timeline, snapping, J/L clip linking, audio detachment, keyframe lanes, canvas gizmos, command palette (`Ctrl+K`), and live diagnostics.

---

## Workspace Architecture

| Crate / App | Role |
|---|---|
| [`apps/desktop`](apps/desktop) (`vicut-desktop`) | Native GPUI desktop editor (`EditorState` + launcher, browser, preview monitor, timeline, inspector, export sheet). |
| [`crates/core`](crates/core) (`vicut-core`) | Pure timeline model: tracks, clips, keyframes, time maps, transitions, captions, shortcuts, validation (no I/O). |
| [`crates/engine-api`](crates/engine-api) (`vicut-engine-api`) | Locked V2 contracts (`VideoFrame` BGRA, `AudioBuffer`, `CanvasSize`, `Revision`, `Compositor`, `VideoDecoder`, `AudioDecoder`). |
| [`crates/media`](crates/media) (`vicut-media`) | Media Foundation + Symphonia decoders, seek index, thumbnails, waveforms, proxy manager, and FFmpeg fallback/export. |
| [`crates/gpu`](crates/gpu) (`vicut-gpu`) | `wgpu`/WGSL compositor, CPU `ReferenceCompositor` golden oracle, `.cube` LUTs, and scopes. |
| [`crates/audio`](crates/audio) (`vicut-audio`) | `MasterClock`, `cpal` SPSC ring-buffer engine, resampler, 3-band EQ, dynamics, ducking, and BS.1770 LUFS meter. |
| [`crates/text`](crates/text) (`vicut-text`) | Bilingual `EN`/`AR` string table, CLDR pluralization, Arabic contextual shaping, and `ASS` subtitle round-trip. |
| [`crates/export`](crates/export) (`vicut-export`) | `ExportJob` state machine, `RenderQueue`, MF `IMFSinkWriter` H.264 encoder, `FCPXML`/`OTIO` interchange, and `.vicutpack`. |
| [`crates/cli`](crates/cli) (`vicut`) | Headless CLI: `validate`, `inspect`, `export`, `render-plan`, and `edl` over `.vicut` project files. |
| [`crates/plugin`](crates/plugin) (`vicut-plugin`) | Plugin manifest and sandbox boundary. |

---

## Brand Identity

VICUT uses a strict 5-color studio palette (Obsidian Dark default + White Light mode):

| Token | Hex | Role |
|---|---|---|
| **Indigo** | `#4F46E5` | Primary accent, active selection, video clips |
| **Obsidian** | `#09090B` | Base dark canvas (`#111114` elevated panels) |
| **White** | `#FFFFFF` | Contrast text and light-mode base |
| **Gold** | `#F59E0B` | Pro accent, snap indicator, text/grade highlights |
| **Red** | `#EF4444` | Playhead, REC indicator, destructive actions |

Brand SVG marks live in [`brand/`](brand/).

---

## Build, Test & CLI

Prerequisites: Rust toolchain (`stable`, edition 2024). On Windows, use the MSVC target for `vicut-desktop` release builds.

```powershell
# Run workspace unit & integration tests
cargo test -p vicut-core -p vicut-engine-api -p vicut-audio -p vicut-export -p vicut-text -p vicut-gpu -p vicut-media -p vicut-cli -p vicut-desktop

# Strict zero-warning check
$env:RUSTFLAGS="-D warnings"
cargo check -p vicut-desktop

# Run the desktop editor
cargo run -p vicut-desktop

# Build release binary (Windows MSVC)
rustup default stable-x86_64-pc-windows-msvc
cargo build --release -p vicut-desktop
```

Headless CLI examples:

```sh
cargo run -p vicut-cli -- --help
cargo run -p vicut-cli -- validate path/to/project.vicut
cargo run -p vicut-cli -- inspect path/to/project.vicut
cargo run -p vicut-cli -- export path/to/project.vicut -o out.mp4
```

Prebuilt Windows artifacts (`vicut-desktop.exe`) are published by the [Build Desktop](.github/workflows/build-desktop.yml) GitHub Actions workflow on every push to `main`.

### Runtime Media Backends & FFmpeg Fallback

Standard playback uses native **Media Foundation** + **Symphonia** + **cpal** with zero external subprocesses. For exotic codecs, thumbnails, or legacy filter-graph export, VICUT discovers `ffmpeg`/`ffprobe` in this order:
`VICUT_FFMPEG` / `VICUT_FFPROBE` env vars -> executable sibling -> `tools/ffmpeg/` (dev fallback) -> `PATH`.

---

## Community

Join the official VICUT community on Telegram:
[t.me/VICUT_OFFICIAL](https://t.me/VICUT_OFFICIAL) — updates, discussion, and support.

## License

VICUT is **source-available under the PolyForm Noncommercial License 1.0.0** — see [LICENSE](LICENSE) (`Copyright 2026 Ali Qatary (VICUT)`). Noncommercial personal, educational, research, and charitable use is permitted; commercial use requires a separate license from the licensor.
