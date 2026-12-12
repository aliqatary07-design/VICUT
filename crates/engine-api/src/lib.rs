//! `vicut-engine-api` — the locked V2 contracts shared by every engine
//! crate (`media`, `gpu`, `audio`, `text`, `export`) and the desktop app.
//!
//! Phase 0 scope (A01 ARCHITECT): only contract surface that already has a
//! first implementation or a test-proven consumer. Hardware-encoder and
//! text-renderer traits are deliberately **not** declared here yet — they
//! land in Phase 6 / Phase 5 together with their first implementations, so
//! this crate never carries speculative dead traits (AGENTS.md rule 1).
//!
//! Domain invariants enforced at this boundary:
//! - Video frames are **BGRA bytes**, `width * height * 4`, matching the
//!   `vicut-media` → GPUI `RenderImage` hand-off (AGENTS.md rule 5).
//! - Audio is interleaved `f32`, finite samples only, whole frames only.
//! - All timeline positions are `vicut_core::MediaTime` ticks
//!   (120_000 ticks/sec); no float-seconds cross this boundary.
//! - Every background job is keyed by a [`Revision`] generation token;
//!   stale results whose revision no longer matches are discarded.
//! - Struct fields are public following `vicut-core` style, so the
//!   invariants above are enforced **at construction** (`new`); engine
//!   consumers revalidate before indexing (the gpu compositor does).
//! - Audio positions must be derived from absolute sample indices
//!   (see `vicut-audio::MasterClock`), never by summing rounded block
//!   durations: `AudioBuffer::duration` rounds to the nearest tick, and
//!   chained rounded durations can still drift.

use std::fmt;

use vicut_core::{BlendMode, MediaTime, TICKS_PER_SECOND};

/// Errors crossing the engine boundary. Failures are always typed — callers
/// surface them to the user (AGENTS.md rule 2), never swallow them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    /// Canvas with a zero dimension.
    InvalidCanvas { width: u32, height: u32 },
    /// Pixel buffer length does not equal `width * height * 4`.
    FrameLengthMismatch { expected: usize, actual: usize },
    /// Argument outside its documented range (named, actionable).
    InvalidArgument(&'static str),
    /// A native backend (Media Foundation, symphonia, cpal) failed. The
    /// message is the backend's own reason, surfaced verbatim so the user
    /// sees *why* native decoding failed and FFmpeg fallback engaged
    /// (AGENTS.md rule 2: zero silent failures).
    BackendFailure(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCanvas { width, height } => {
                write!(f, "invalid canvas size {width}x{height}")
            }
            Self::FrameLengthMismatch { expected, actual } => {
                write!(
                    f,
                    "frame byte length {actual} does not match expected {expected}"
                )
            }
            Self::InvalidArgument(reason) => write!(f, "invalid argument: {reason}"),
            Self::BackendFailure(reason) => write!(f, "native backend failure: {reason}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// Result alias used across the V2 engine crates.
pub type EngineResult<T> = Result<T, EngineError>;

/// Hard safety ceiling for engine canvases, in pixels (64 Mpx — above
/// 8K UHD at 33 Mpx). This is a non-configurable engine bound against
/// unbounded allocations from caller-supplied sizes; settings-driven
/// preview limits (which may only *lower* it) are a desktop concern.
pub const MAX_CANVAS_PIXELS: u64 = 67_108_864;

/// Export/preview canvas dimensions in pixels. Both dimensions must be
/// non-zero, fit in `usize` when addressed as BGRA bytes, and stay at or
/// under [`MAX_CANVAS_PIXELS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CanvasSize {
    pub width: u32,
    pub height: u32,
}

impl CanvasSize {
    pub fn new(width: u32, height: u32) -> EngineResult<Self> {
        let canvas = Self { width, height };
        canvas.validate()?;
        Ok(canvas)
    }

    pub fn validate(&self) -> EngineResult<()> {
        if self.width == 0 || self.height == 0 {
            return Err(EngineError::InvalidCanvas {
                width: self.width,
                height: self.height,
            });
        }
        // Overflow of the pixel or byte count is a canvas error, not a
        // panic. (u32::MAX² fits in u64/usize; only the BGRA byte length
        // overflows — a canvas whose frame bytes cannot be addressed is
        // not a usable canvas.) Sizes above the safety ceiling are also
        // rejected so a frame allocation is always bounded.
        self.byte_len()?;
        if u64::from(self.width) * u64::from(self.height) > MAX_CANVAS_PIXELS {
            return Err(EngineError::InvalidArgument(
                "canvas exceeds the maximum supported pixel count",
            ));
        }
        Ok(())
    }

    pub fn pixel_count(&self) -> EngineResult<usize> {
        let pixels = u64::from(self.width).checked_mul(u64::from(self.height));
        match pixels.and_then(|p| usize::try_from(p).ok()) {
            Some(count) => Ok(count),
            None => Err(EngineError::InvalidArgument(
                "canvas pixel count overflows usize",
            )),
        }
    }

    /// Bytes in one BGRA frame at this canvas size (`pixels * 4`).
    pub fn byte_len(&self) -> EngineResult<usize> {
        self.pixel_count()?
            .checked_mul(4)
            .ok_or(EngineError::InvalidArgument(
                "canvas byte length overflows usize",
            ))
    }
}

/// One decoded video frame: BGRA bytes, `width * height * 4` long.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub pts: MediaTime,
    pub bgra: Vec<u8>,
}

impl VideoFrame {
    pub fn new(width: u32, height: u32, pts: MediaTime, bgra: Vec<u8>) -> EngineResult<Self> {
        let canvas = CanvasSize::new(width, height)?;
        let expected = canvas.byte_len()?;
        if bgra.len() != expected {
            return Err(EngineError::FrameLengthMismatch {
                expected,
                actual: bgra.len(),
            });
        }
        Ok(Self {
            width,
            height,
            pts,
            bgra,
        })
    }
}

/// One decoded audio block: interleaved `f32` samples starting at `start`.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: u16,
    pub start: MediaTime,
    pub samples: Vec<f32>,
}

impl AudioBuffer {
    pub fn new(
        sample_rate: u32,
        channels: u16,
        start: MediaTime,
        samples: Vec<f32>,
    ) -> EngineResult<Self> {
        if sample_rate == 0 {
            return Err(EngineError::InvalidArgument("sample_rate must be > 0"));
        }
        if channels == 0 {
            return Err(EngineError::InvalidArgument("channels must be > 0"));
        }
        if samples.len() % usize::from(channels) != 0 {
            return Err(EngineError::InvalidArgument(
                "sample count must be a whole number of channel frames",
            ));
        }
        if !samples.iter().all(|s| s.is_finite()) {
            return Err(EngineError::InvalidArgument("samples must be finite"));
        }
        Ok(Self {
            sample_rate,
            channels,
            start,
            samples,
        })
    }

    /// Interleaved frames per channel.
    pub fn frame_count(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / usize::from(self.channels)
        }
    }

    /// Block duration in timeline ticks, derived from the sample count
    /// and rounded to the nearest tick. Chained positions must be derived
    /// from absolute sample indices (see crate docs), not by summing
    /// these rounded durations.
    pub fn duration(&self) -> MediaTime {
        if self.sample_rate == 0 {
            return MediaTime::ZERO;
        }
        let ticks = (i128::from(self.frame_count() as u64) * i128::from(TICKS_PER_SECOND)
            + i128::from(self.sample_rate / 2))
            / i128::from(self.sample_rate);
        MediaTime(i64::try_from(ticks).unwrap_or(i64::MAX))
    }

    /// End exclusive: `start + duration`.
    pub fn end(&self) -> MediaTime {
        self.start.saturating_add(self.duration())
    }
}

/// Monotonic generation token for background jobs (AGENTS.md rule 3).
/// Results produced under a superseded revision are discarded by callers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub u64);

impl Revision {
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// One compositor input: a frame, its blend mode and its opacity (0..=1).
#[derive(Clone, Debug, PartialEq)]
pub struct CompositeLayer {
    pub frame: VideoFrame,
    pub blend: BlendMode,
    pub opacity: f32,
}

impl CompositeLayer {
    pub fn new(frame: VideoFrame, blend: BlendMode, opacity: f32) -> EngineResult<Self> {
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err(EngineError::InvalidArgument(
                "opacity must be finite and in 0..=1",
            ));
        }
        Ok(Self {
            frame,
            blend,
            opacity,
        })
    }
}

/// Frame-accurate video decoding. Implementations: `vicut-media`
/// (Media Foundation + D3D11VA, Phase 1; ffmpeg subprocess until then).
pub trait VideoDecoder: Send + Sync {
    /// Decode the frame presented at timeline time `at`.
    fn decode_at(&self, at: MediaTime) -> EngineResult<VideoFrame>;
    /// Total source duration in timeline ticks.
    fn duration(&self) -> MediaTime;
}

/// Range audio decoding producing whole interleaved blocks.
pub trait AudioDecoder: Send + Sync {
    /// Decode `[start, start + duration)` as interleaved samples.
    fn decode_range(&self, start: MediaTime, duration: MediaTime) -> EngineResult<AudioBuffer>;
}

/// Multi-layer frame compositing onto a canvas at a presentation time.
/// Implementations: `vicut-gpu` reference CPU compositor (Phase 0) and the
/// wgpu compositor (Phase 2) — preview and export share this one contract.
pub trait Compositor: Send + Sync {
    fn composite(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
    ) -> EngineResult<VideoFrame>;
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubVideoDecoder {
        duration: MediaTime,
    }

    impl VideoDecoder for StubVideoDecoder {
        fn decode_at(&self, at: MediaTime) -> EngineResult<VideoFrame> {
            VideoFrame::new(1, 1, at, vec![10, 20, 30, 255])
        }

        fn duration(&self) -> MediaTime {
            self.duration
        }
    }

    struct StubAudioDecoder;

    impl AudioDecoder for StubAudioDecoder {
        fn decode_range(&self, start: MediaTime, duration: MediaTime) -> EngineResult<AudioBuffer> {
            let frames = duration.as_ticks() * 48_000 / TICKS_PER_SECOND;
            AudioBuffer::new(48_000, 1, start, vec![0.0; frames as usize])
        }
    }

    #[test]
    fn canvas_rejects_zero_and_overflow() {
        assert!(matches!(
            CanvasSize::new(0, 10),
            Err(EngineError::InvalidCanvas { .. })
        ));
        assert_eq!(
            CanvasSize::new(320, 240).unwrap().byte_len().unwrap(),
            320 * 240 * 4
        );
        let huge = CanvasSize {
            width: u32::MAX,
            height: u32::MAX,
        };
        assert!(huge.validate().is_err());
        // Allocation-bound ceiling: 100_000x100_000 addressable but rejected.
        assert!(CanvasSize::new(100_000, 100_000).is_err());
        assert!(CanvasSize::new(8_000, 8_000).is_ok());
    }

    #[test]
    fn frame_length_is_checked() {
        assert!(VideoFrame::new(2, 2, MediaTime::ZERO, vec![0; 16]).is_ok());
        assert!(matches!(
            VideoFrame::new(2, 2, MediaTime::ZERO, vec![0; 15]),
            Err(EngineError::FrameLengthMismatch {
                expected: 16,
                actual: 15
            })
        ));
    }

    #[test]
    fn audio_duration_math_rounds_to_nearest_tick() {
        // 48_000 mono samples at 48 kHz == exactly 1 second == 120_000 ticks.
        let buf = AudioBuffer::new(48_000, 1, MediaTime::ZERO, vec![0.0; 48_000]).unwrap();
        assert_eq!(buf.frame_count(), 48_000);
        assert_eq!(buf.duration().as_ticks(), TICKS_PER_SECOND);
        assert_eq!(buf.end().as_ticks(), TICKS_PER_SECOND);
        // Stereo block: interleaving must divide evenly.
        let stereo = AudioBuffer::new(44_100, 2, MediaTime::ZERO, vec![0.0; 44_100 * 2]).unwrap();
        assert_eq!(stereo.duration().as_ticks(), TICKS_PER_SECOND);
        assert!(AudioBuffer::new(48_000, 2, MediaTime::ZERO, vec![0.0; 3]).is_err());
        assert!(AudioBuffer::new(0, 1, MediaTime::ZERO, vec![]).is_err());
        assert!(AudioBuffer::new(48_000, 1, MediaTime::ZERO, vec![f32::NAN]).is_err());
        // Non-dividing durations round to the nearest tick (1 frame at
        // 48 kHz = 2.5 ticks -> 3; 1024 frames at 44.1 kHz = 2786.39 -> 2786).
        let one = AudioBuffer::new(48_000, 1, MediaTime::ZERO, vec![0.0]).unwrap();
        assert_eq!(one.duration().as_ticks(), 3);
        let chunk = AudioBuffer::new(44_100, 1, MediaTime::ZERO, vec![0.0; 1024]).unwrap();
        assert_eq!(chunk.duration().as_ticks(), 2_786);
    }

    #[test]
    fn revision_advances_monotonically() {
        assert_eq!(Revision::default().0, 0);
        assert_eq!(Revision(41).next().0, 42);
        assert_eq!(Revision(u64::MAX).next().0, u64::MAX);
    }

    #[test]
    fn layer_opacity_is_validated() {
        let frame = VideoFrame::new(1, 1, MediaTime::ZERO, vec![0, 0, 0, 255]).unwrap();
        assert!(CompositeLayer::new(frame.clone(), BlendMode::Normal, 1.0).is_ok());
        assert!(CompositeLayer::new(frame.clone(), BlendMode::Normal, 1.5).is_err());
        assert!(CompositeLayer::new(frame, BlendMode::Normal, f32::NAN).is_err());
    }

    #[test]
    fn decoder_traits_are_implementable_and_usable() {
        let video = StubVideoDecoder {
            duration: MediaTime::from_seconds(2.0),
        };
        let frame = video.decode_at(MediaTime::from_seconds(0.5)).unwrap();
        assert_eq!(frame.pts.as_ticks(), 60_000);
        assert_eq!(video.duration().as_ticks(), 240_000);

        let audio = StubAudioDecoder;
        let buf = audio
            .decode_range(MediaTime::ZERO, MediaTime::from_seconds(0.5))
            .unwrap();
        assert_eq!(buf.frame_count(), 24_000);
        assert_eq!(buf.duration().as_ticks(), 60_000);
    }

    #[test]
    fn backend_failure_surfaces_its_reason() {
        let err = EngineError::BackendFailure("MF_READWRITE_E_UNSUPPORTED_FORMAT".to_string());
        assert_eq!(
            err.to_string(),
            "native backend failure: MF_READWRITE_E_UNSUPPORTED_FORMAT"
        );
        assert!(matches!(err, EngineError::BackendFailure(_)));
    }
}
