# NOTICE — VICUT

VICUT is distributed under the PolyForm Noncommercial License 1.0.0; see
[LICENSE](LICENSE) (`Copyright 2026 Ali Qatary (VICUT)`). The source is
publicly available for noncommercial use; commercial use requires a
separate license.

## 1. VICUT-original work

Copyright 2026 Ali Qatary (VICUT).

Original work includes, among other things:

- `crates/core` — shared project model (tracks, clips, keyframes, time maps,
  transitions, captions, validation)
- `crates/media` — pure-Rust media engine (FFmpeg discovery, probing,
  decode, thumbnails, waveforms, compositing, MP4 export) plus the FFmpeg
  build recipe in `crates/media/setup`
- `crates/cli` — headless CLI (`validate`, `inspect`, `export`,
  `render-plan`, `edl`)
- `crates/plugin` — extension platform
- `apps/desktop` — native GPUI editor (shell, panels, preview, audio
  playback, project files)
- `brand/marks/vicut-*.svg`, GitHub workflows, and the audit reports
  under `docs/`

## 2. Third-party dependencies and assets

VICUT builds on third-party open-source software under their own licenses.
The authoritative inventory is the committed lockfile (`Cargo.lock`)
together with the manifests (`Cargo.toml`, `crates/*/Cargo.toml`,
`apps/desktop/Cargo.toml`). Notable components include:

- Desktop: [GPUI](https://www.gpui.rs) (Apache-2.0), `image`, `rodio`/`cpal`
- Media: FFmpeg is invoked as an external child process and is **never
  vendored**; builds are fetched at build time via
  `.github/workflows/media-deps.yml` and `crates/media/setup/ffmpeg.json`
  (LGPL shared builds). If you redistribute VICUT with FFmpeg, include the
  FFmpeg license text and your exact configure flags.

No additional vendored third-party code is shipped beyond what is listed
above. Before distributing binaries, review the licenses of the locked
dependency closure.
