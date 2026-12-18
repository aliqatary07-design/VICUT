//! `vicut-media` — the pure-Rust media engine shared by the VICUT desktop
//! app and CLI.
//!
//! Phase 1 design: **native-first, FFmpeg as explicit fallback**. Video
//! decodes in-process via Media Foundation ([`mf_video`]) and audio via
//! symphonia ([`native_audio`]); the legacy child-process ffmpeg paths
//! remain only as a user-visible fallback for unsupported codecs and for
//! offline proxy transcoding ([`proxy`]). Every external invocation goes
//! through `std::process::Command::args` (never a shell) with
//! `CREATE_NO_WINDOW`, binaries are located by
//! [`MediaBinaries::discover`], and all failures surface as typed
//! [`MediaError`]s / [`vicut_engine_api::EngineError`]s.
//!
//! Time is exchanged in `i64` *ticks* at [`TICKS_PER_SECOND`] ticks per
//! second (120_000), matching the tick domain used by `vicut-core`;
//! engine-facing APIs cross into `vicut_core::MediaTime` at the
//! [`vicut_engine_api`] boundary.
//!
//! Modules:
//! - [`process`] — binary discovery + safe child-process runner.
//! - [`probe`] — ffprobe JSON probing with an `ffmpeg -i` stderr fallback.
//! - [`decode`] — seekable BGRA frame decoding: native/FFmpeg auto source,
//!   playback streams, FPS resampling, bounded caches.
//! - [`seek_index`] — frame-accurate PTS index (CFR/VFR) from a demux scan.
//! - [`mf_video`] — Media Foundation `IMFSourceReader` decoder (Windows).
//! - [`native_audio`] — symphonia in-process audio decoding to 48 kHz stereo.
//! - [`proxy`] — bounded background proxy manager (offline transcoding).
//! - [`thumbnail`] — PNG thumbnails at a timestamp.
//! - [`waveform`] — downmixed PCM peaks for timeline waveforms.
//! - [`export`] — MP4 export: pure argv builder + progress/cancel runner.
//! - [`composite`] — pure-Rust multi-layer BGRA preview compositor.
//! - [`audio`] — PCM decoding (FFmpeg fallback) + a pure timeline mixer.

pub mod audio;
pub mod composite;
pub mod decode;
pub mod error;
pub mod export;
pub mod grade;
pub mod mf_video;
pub mod native_audio;
pub mod probe;
pub mod process;
pub mod proxy;
pub mod seek_index;
pub mod thumbnail;
pub mod waveform;

pub use audio::{
    AudioCache, AudioMixSegment, DecodedAudio, decode_audio_pcm, decode_audio_pcm_range,
    mix_audio_window,
};
pub use composite::{CompositeLayer, composite_layers};
pub use decode::{
    AutoFrameSource, BoundedFrameCache, DecodeEngineKind, DecodedFrame, FfmpegFrameSource,
    FpsResampler, FrameCache, FrameKey, FrameSource, PlaybackStream, VIDEO_STREAM_BUFFER_FRAMES,
    VideoPlaybackStream, VideoStreamConfig, open_playback_stream,
};
pub use error::MediaError;
pub use export::{
    ExportAudioSegment, ExportPreset, ExportProgress, ExportSettings, ExportSpec,
    ExportTextOverlay, ExportTransition, ExportVideoSegment, TransitionDirection, TransitionKind,
    available_hw_video_encoders, build_export_args, default_font_path, resolve_export_video_codec,
    run_export,
};
pub use grade::{ColorGrade, apply_color_grade};
pub use mf_video::{MediaFoundationDecoder, MfOptions, MfVideoStream, scale_bgra_bilinear};
pub use native_audio::{
    NATIVE_CHANNELS, NATIVE_SAMPLE_RATE, SymphoniaAudioDecoder, decode_audio_range_auto,
};
pub use probe::{MediaInfo, probe_media};
pub use process::{MediaBinaries, ffmpeg_version};
pub use proxy::{FfmpegProxyTranscoder, ProxyJob, ProxyManager, ProxyTranscoder, proxy_path_for};
pub use seek_index::SeekIndex;
pub use thumbnail::thumbnail_png;
pub use waveform::waveform_peaks;

/// Ticks per second in the shared project time domain.
pub const TICKS_PER_SECOND: i64 = 120_000;

/// Convert ticks to fractional seconds (for ffmpeg `-ss`/`-t` arguments).
pub fn ticks_to_seconds(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_SECOND as f64
}

/// Convert fractional seconds to ticks, rounded to the nearest tick.
pub fn seconds_to_ticks(seconds: f64) -> i64 {
    (seconds * TICKS_PER_SECOND as f64).round() as i64
}
