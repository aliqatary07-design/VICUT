//! `vicut-media` — the pure-Rust media engine shared by the VICUT desktop
//! app and CLI.
//!
//! Phase 1 design: **child-process ffmpeg/ffprobe, zero C-FFI dependencies**.
//! Every external invocation goes through `std::process::Command::args`
//! (never a shell), binaries are located by [`MediaBinaries::discover`], and
//! all failures surface as typed [`MediaError`]s.
//!
//! Time is exchanged in `i64` *ticks* at [`TICKS_PER_SECOND`] ticks per
//! second (120_000), matching the tick domain used by `vicut-core`, but this
//! crate deliberately does not depend on `vicut-core` — ticks are plain
//! integers at this boundary.
//!
//! Modules:
//! - [`process`] — binary discovery + safe child-process runner.
//! - [`probe`] — ffprobe JSON probing with an `ffmpeg -i` stderr fallback.
//! - [`decode`] — seekable BGRA frame decoding behind a trait + an LRU cache.
//! - [`thumbnail`] — PNG thumbnails at a timestamp.
//! - [`waveform`] — downmixed PCM peaks for timeline waveforms.
//! - [`export`] — MP4 export: pure argv builder + progress/cancel runner.
//! - [`composite`] — pure-Rust multi-layer BGRA preview compositor.
//! - [`audio`] — PCM decoding via ffmpeg + a pure timeline audio mixer.

pub mod audio;
pub mod composite;
pub mod decode;
pub mod error;
pub mod export;
pub mod grade;
pub mod probe;
pub mod process;
pub mod thumbnail;
pub mod waveform;

pub use audio::{
    AudioCache, AudioMixSegment, DecodedAudio, decode_audio_pcm, decode_audio_pcm_range,
    mix_audio_window,
};
pub use composite::{CompositeLayer, composite_layers};
pub use decode::{
    DecodedFrame, FfmpegFrameSource, FrameCache, FrameKey, FrameSource, VIDEO_STREAM_BUFFER_FRAMES,
    VideoPlaybackStream, VideoStreamConfig,
};
pub use error::MediaError;
pub use export::{
    ExportAudioSegment, ExportPreset, ExportProgress, ExportSettings, ExportSpec,
    ExportTextOverlay, ExportTransition, ExportVideoSegment, TransitionDirection, TransitionKind,
    build_export_args, default_font_path, run_export,
};
pub use grade::{ColorGrade, apply_color_grade};
pub use probe::{MediaInfo, probe_media};
pub use process::{MediaBinaries, ffmpeg_version};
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
