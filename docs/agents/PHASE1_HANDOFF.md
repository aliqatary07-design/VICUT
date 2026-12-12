# Phase 1 Handoff (A01 → Phase 2)

Records what Phase 1 shipped, the locked contracts Phase 2 builds on,
and the deviations that must not be forgotten. Companion:
`docs/ARCHITECTURE_V2.md` §6–§8 (deviations + risks).

## Shipped

- `vicut-engine-api`: `EngineError::BackendFailure(String)` for dynamic
  native-backend reasons (MF/symphonia/cpal). All other errors stay typed.
- `crates/media`:
  - `seek_index::SeekIndex` — demux-built PTS table (CFR+VFR; packets
    sorted/deduped because isomp4 emits decode order). API:
    `build(Vec<(MediaTime, bool)>)`, `frame_at_or_before`,
    `frame_index_at`, `duration` (saturating). Keyframe flag: entry 0
    only (symphonia 0.5.5 `Packet` has no keyframe flag).
  - `native_audio::SymphoniaAudioDecoder` — `AudioDecoder` impl,
    normalized 48 kHz interleaved stereo f32, exact PTS, silence
    gap-fill anchored at the requested start. `decode_audio_range_auto`
    = native-first with chained FFmpeg fallback.
  - `mf_video::MediaFoundationDecoder` — `VideoDecoder` impl over MF
    `IMFSourceReader` + D3D11VA (RGB32 → BGRA, stride-sign handled,
    `MAX_CANVAS_PIXELS` enforced before allocation). `decode_note()`
    surfaces hardware/index fallbacks; `MfVideoStream` reader thread
    surfaces errors via `take_stream_error()`. Non-Windows stub returns
    typed `BackendFailure`.
  - `decode::AutoFrameSource` (native-first, fallback latch, decoder
    cache capped at 8, `engine_detail()` label), `PlaybackStream`
    (native/Ffmpeg), `FpsResampler`, `BoundedFrameCache`
    (byte-budget LRU; budget = Settings `cache_mb`).
  - `proxy::ProxyManager` — bounded (64) cancellable generation-keyed
    background proxy generation with disk cap + oldest-first eviction.
    Transcender is interim FFmpeg (offline only, never playback);
    MF encode replaces it in Phase 6.
- `crates/audio`: `resample_interleaved`, `SmoothedGain`
  (click-free slew), `AudioEngineCore` render (lock-free callback:
  pop/gain/atomic advance only; underrun → gain slews to 0 and silence
  still advances the timeline; flush blocks do NOT advance the clock),
  `CpalAudioEngine` (`push_samples -> bool` = all input queued;
  `stop()` flush-consume with bounded wait, typed failure if unconsumed).
- `apps/desktop`: rodio removed. Settings gains `decode_engine`
  (`native`/`ffmpeg`, default native) and `proxy_disk_cap_mb`
  (default 2048); helpers `native_decode_enabled()`,
  `proxy_cap_bytes()`, `frame_cache_bytes()`. Editor: AutoFrameSource
  preview decode, PlaybackStream, MasterClock-locked playhead in
  `playback_advance`, skip-already-played audio head on chunk replace,
  live "Active decoder" label (+ proxy cache size), proxy enqueue on
  import (deduped by record, silent when FFmpeg absent — proxies are
  optional; playback never depends on them).

## Verified metrics (executed locally)

- Scoped fmt clean (9 gated packages).
- `cargo test --locked` (6 locally-linkable pkgs, `-D warnings`):
  **110 passed** — core 71, audio 12 (60-min simulated drift = 0 ticks;
  < 8 ms gate is 960 samples at 48 kHz), engine-api 7, gpu 9, text 5,
  export 6.
- `cargo check --locked -p vicut-media -p vicut-cli --all-targets`:
  exit 0. Media/cli tests run in CI (local GNU toolchain cannot link
  windows-crate test binaries without dlltool); desktop compiles on
  CI windows-latest MSVC only. **Do not claim local media/desktop
  results.**

## Locked invariants for Phase 2

1. Absolute sample indices are the only clock truth (`MasterClock`);
   flush blocks never advance it; underrun silence does.
2. Native-first with labelled fallback: any FFmpeg engagement must be
   visible (`engine_detail()`/status), never silent substitution.
3. No allocation/lock/IO in the cpal callback. Control-side calls
   (push/stop) may block briefly with typed failure, never panic.
4. COM: `CoInitializeEx` MTA tolerated codes, `MFStartup` gated,
   never `CoUninitialize`/`MFShutdown` on pooled threads; every
   `Lock` paired with `Unlock` on all paths (RAII guard).
5. `MAX_CANVAS_PIXELS` ceiling on every native/dest dimension product;
   checked/saturating arithmetic at every public boundary.
6. Settings-first: cache budgets, proxy cap, decode engine are
   settings fields with UI, not constants.
7. Dead public surface is deleted, not kept "for later" (A09 sweeps
   enforce this every round).

## Deviations / accepted gaps (honest list)

- Shadow-compare MF-vs-ffmpeg probe parity: NOT implemented (deferred).
- "0 MB binaries" = zero ffmpeg on the standard-codec playback path;
  explicit fallback may still engage ffmpeg (labelled).
- Import thumbnails still use FFmpeg (`dialogs.rs`).
- Proxy preview auto-swap NOT wired (proxies generate in background;
  preview still decodes originals natively). PLAN.md P0 tracks this.
- SeekIndex duration is the authority (MF duration unreachable via
  reader in windows 0.61.3).
- Desktop `#[cfg(test)]` still not compiled by CI (accepted Phase 0 gap).

## Phase 2 entry criteria

- Phase 1 CI green on windows-latest (media tests + desktop MSVC build).
- `wgpu` signatures verified against the exact registry version first
  (same discipline as windows 0.61.3 / symphonia 0.5.5 here);
  `ReferenceCompositor` remains the golden model for parity tests.
