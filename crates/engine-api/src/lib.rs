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

use std::sync::Arc;

use vicut_core::{
    BlendMode, ColorGrade, MaskKind, MediaTime, TICKS_PER_SECOND, TransitionDirection,
    TransitionType,
};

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

/// Drop shadow rendered beneath a layer (all values in canvas pixels /
/// normalized color; `blur_px` is the box-blur radius).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropShadow {
    pub dx: f32,
    pub dy: f32,
    pub blur_px: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub opacity: f32,
}

impl DropShadow {
    pub fn validate(&self) -> EngineResult<()> {
        let finite = [
            self.dx,
            self.dy,
            self.blur_px,
            self.r,
            self.g,
            self.b,
            self.opacity,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite || !(0.0..=256.0).contains(&self.blur_px) || !(0.0..=1.0).contains(&self.opacity)
        {
            return Err(EngineError::InvalidArgument(
                "drop shadow values must be finite, blur in 0..=256, opacity in 0..=1",
            ));
        }
        Ok(())
    }
}

/// 2D layer placement. Semantics (shared by CPU reference and wgpu):
/// the source is first cropped (fractions of the source frame), flipped,
/// then mapped so its anchor point (fraction of the cropped frame) lands
/// at (`pos_x`, `pos_y`) in canvas pixels, scaled by (`scale_x`,
/// `scale_y`) and rotated by `rotation_deg` (clockwise, degrees).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerTransform {
    pub pos_x: f32,
    pub pos_y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation_deg: f32,
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub crop_left: f32,
    pub crop_top: f32,
    pub crop_right: f32,
    pub crop_bottom: f32,
    pub flip_h: bool,
    pub flip_v: bool,
    pub corner_radius_px: f32,
    pub shadow: Option<DropShadow>,
}

impl Default for LayerTransform {
    fn default() -> Self {
        Self {
            pos_x: 0.0,
            pos_y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
            anchor_x: 0.0,
            anchor_y: 0.0,
            crop_left: 0.0,
            crop_top: 0.0,
            crop_right: 0.0,
            crop_bottom: 0.0,
            flip_h: false,
            flip_v: false,
            corner_radius_px: 0.0,
            shadow: None,
        }
    }
}

impl LayerTransform {
    pub fn validate(&self) -> EngineResult<()> {
        let finite = [
            self.pos_x,
            self.pos_y,
            self.scale_x,
            self.scale_y,
            self.rotation_deg,
            self.anchor_x,
            self.anchor_y,
            self.crop_left,
            self.crop_top,
            self.crop_right,
            self.crop_bottom,
            self.corner_radius_px,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite
            || self.scale_x == 0.0
            || self.scale_y == 0.0
            || !(0.0..=1.0).contains(&self.anchor_x)
            || !(0.0..=1.0).contains(&self.anchor_y)
            || !(0.0..=1.0).contains(&self.crop_left)
            || !(0.0..=1.0).contains(&self.crop_top)
            || !(0.0..=1.0).contains(&self.crop_right)
            || !(0.0..=1.0).contains(&self.crop_bottom)
            || self.crop_left + self.crop_right >= 1.0
            || self.crop_top + self.crop_bottom >= 1.0
            || self.corner_radius_px < 0.0
        {
            return Err(EngineError::InvalidArgument(
                "layer transform must be finite with non-zero scale, anchors/crops in 0..=1, crops not covering the frame",
            ));
        }
        if let Some(shadow) = &self.shadow {
            shadow.validate()?;
        }
        Ok(())
    }
}

/// Canvas-space mask: center/half-sizes are fractions of the canvas,
/// `feather` is a canvas fraction soft-edge width (0 = hard edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskParams {
    pub kind: MaskKind,
    pub cx: f32,
    pub cy: f32,
    pub half_w: f32,
    pub half_h: f32,
    pub rotation_deg: f32,
    pub feather: f32,
    pub invert: bool,
}

impl MaskParams {
    pub fn validate(&self) -> EngineResult<()> {
        let finite = [
            self.cx,
            self.cy,
            self.half_w,
            self.half_h,
            self.rotation_deg,
            self.feather,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite
            || self.half_w <= 0.0
            || self.half_h <= 0.0
            || !(0.0..=1.0).contains(&self.feather)
        {
            return Err(EngineError::InvalidArgument(
                "mask params must be finite with positive half-sizes and feather in 0..=1",
            ));
        }
        Ok(())
    }
}

/// Chroma key: normalized key color; `similarity` is the fully-transparent
/// distance threshold (0..=1 of the RGB cube diagonal), `smoothness` the
/// soft-edge width beyond it, `spill` the green-spill suppression strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChromaKeyParams {
    pub key_r: f32,
    pub key_g: f32,
    pub key_b: f32,
    pub similarity: f32,
    pub smoothness: f32,
    pub spill: f32,
}

impl ChromaKeyParams {
    pub fn validate(&self) -> EngineResult<()> {
        let finite = [
            self.key_r,
            self.key_g,
            self.key_b,
            self.similarity,
            self.smoothness,
            self.spill,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite
            || !(0.0..=1.0).contains(&self.key_r)
            || !(0.0..=1.0).contains(&self.key_g)
            || !(0.0..=1.0).contains(&self.key_b)
            || !(0.0..=1.0).contains(&self.similarity)
            || !(0.0..=1.0).contains(&self.smoothness)
            || !(0.0..=1.0).contains(&self.spill)
        {
            return Err(EngineError::InvalidArgument(
                "chroma key params must be finite and in 0..=1",
            ));
        }
        Ok(())
    }
}

/// Incoming-layer transition driven by the core transition vocabulary.
/// `progress` is the exact normalized transition position (0..=1).
/// Mapping: CrossDissolve/Fade modulate opacity (Fade = dip), Wipe reveals
/// along `direction`, Slide/Push offset along `direction`, Zoom scales +
/// fades, Blur box-blurs by `progress`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerTransition {
    pub kind: TransitionType,
    pub direction: TransitionDirection,
    pub progress: f32,
}

impl LayerTransition {
    pub fn validate(&self) -> EngineResult<()> {
        if !self.progress.is_finite() || !(0.0..=1.0).contains(&self.progress) {
            return Err(EngineError::InvalidArgument(
                "transition progress must be finite and in 0..=1",
            ));
        }
        Ok(())
    }
}

/// Immutable 3D LUT (`size³` RGB triples, red varies fastest, values in
/// `0.0..=1.0` input space).
#[derive(Clone, Debug, PartialEq)]
pub struct Lut3d {
    pub size: u32,
    pub data: Vec<f32>,
}

impl Lut3d {
    pub fn validate(&self) -> EngineResult<()> {
        let expected = (self.size as usize)
            .checked_mul(self.size as usize)
            .and_then(|n| n.checked_mul(self.size as usize))
            .and_then(|n| n.checked_mul(3));
        match expected {
            Some(expected)
                if (2..=65).contains(&self.size)
                    && self.data.len() == expected
                    && self.data.iter().all(|v| v.is_finite()) =>
            {
                Ok(())
            }
            _ => Err(EngineError::InvalidArgument(
                "LUT must have size 2..=65 with exactly size^3*3 finite values",
            )),
        }
    }
}

/// Strict `.cube` parser: requires `LUT_3D_SIZE`, accepts `TITLE` /
/// `DOMAIN_MIN` / `DOMAIN_MAX` lines (domain is the unit cube — inputs are
/// clamped to it), `#` comments and blank lines; the table must contain
/// exactly `size³` RGB triples of finite floats.
pub fn parse_cube(text: &str) -> EngineResult<Lut3d> {
    let mut size: Option<u32> = None;
    let mut data: Vec<f32> = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let head = parts.next().unwrap_or("");
        match head {
            "TITLE" | "DOMAIN_MIN" | "DOMAIN_MAX" => {}
            "LUT_1D_SIZE" => {
                return Err(EngineError::InvalidArgument(
                    "1D LUTs are not supported; expected LUT_3D_SIZE",
                ));
            }
            "LUT_3D_SIZE" => {
                let token = parts
                    .next()
                    .ok_or(EngineError::InvalidArgument("LUT_3D_SIZE requires a value"))?;
                let parsed: u32 = token.parse().map_err(|_| {
                    EngineError::InvalidArgument("LUT_3D_SIZE must be a positive integer")
                })?;
                if !(2..=65).contains(&parsed) {
                    return Err(EngineError::InvalidArgument(
                        "LUT_3D_SIZE must be in 2..=65",
                    ));
                }
                if size.is_some() {
                    return Err(EngineError::InvalidArgument("duplicate LUT_3D_SIZE"));
                }
                size = Some(parsed);
            }
            _ if head
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '.') =>
            {
                // `head` is token 0; `parts` yields the remaining tokens.
                let mut tokens = parts.collect::<Vec<&str>>();
                tokens.insert(0, head);
                if tokens.len() != 3 {
                    return Err(EngineError::InvalidArgument(
                        "LUT data rows must have exactly 3 values",
                    ));
                }
                for token in tokens {
                    let value: f32 = token.parse().map_err(|_| {
                        EngineError::InvalidArgument("LUT data values must be finite numbers")
                    })?;
                    data.push(value);
                }
            }
            _ => {
                return Err(EngineError::InvalidArgument(
                    "unsupported .cube line; expected TITLE, LUT_3D_SIZE, DOMAIN_* or data",
                ));
            }
        }
    }
    let size = size.ok_or(EngineError::InvalidArgument(
        "missing LUT_3D_SIZE in .cube file",
    ))?;
    let lut = Lut3d { size, data };
    lut.validate()?;
    Ok(lut)
}

/// Live video scopes over one composited frame. Binning is canonical
/// (shared by CPU reference and wgpu compute): histograms index by byte
/// value; luma is Rec.601 rounded; `waveform[col][row]` with col =
/// luma*64/256 and row = frame-row*64/height (row 0 = top);
/// `vectorscope[u][v]` maps (B−luma)/255 and (R−luma)/255 from −1..1
/// into 0..64 bins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scopes {
    pub rgb_hist: [[u32; 256]; 3],
    pub luma_hist: [u32; 256],
    pub waveform: [[u32; 64]; 64],
    pub vectorscope: [[u32; 64]; 64],
}

impl Scopes {
    pub const EMPTY: Self = Self {
        rgb_hist: [[0; 256]; 3],
        luma_hist: [0; 256],
        waveform: [[0; 64]; 64],
        vectorscope: [[0; 64]; 64],
    };

    /// Accumulate one BGRA pixel at frame row `row` of `height` rows.
    pub fn accumulate_bgra(&mut self, bgra: &[u8], row: u32, height: u32) {
        let (b, g, r) = (bgra[0] as u32, bgra[1] as u32, bgra[2] as u32);
        self.rgb_hist[0][r as usize] += 1;
        self.rgb_hist[1][g as usize] += 1;
        self.rgb_hist[2][b as usize] += 1;
        let luma = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32).round() as i32;
        let luma = luma.clamp(0, 255) as u32;
        self.luma_hist[luma as usize] += 1;
        let col = ((luma * 64) / 256).min(63) as usize;
        let row_bin = if height == 0 {
            0
        } else {
            ((row * 64) / height).min(63) as usize
        };
        self.waveform[col][row_bin] += 1;
        let lf = luma as f32 / 255.0;
        let u_bin = (((b as f32 / 255.0 - lf) * 0.5 + 0.5) * 63.0)
            .round()
            .clamp(0.0, 63.0) as usize;
        let v_bin = (((r as f32 / 255.0 - lf) * 0.5 + 0.5) * 63.0)
            .round()
            .clamp(0.0, 63.0) as usize;
        self.vectorscope[u_bin][v_bin] += 1;
    }
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Canonical color grade on one normalized pixel, shared by the CPU
/// reference, the wgpu fragment shader and the media byte mirror so
/// preview == export. Order: exposure/brightness gain → contrast around
/// 128/255 → saturation around Rec.601 luma → temperature → vibrance
/// (undersaturation-weighted) → highlights/shadows/whites/blacks tonal
/// windows → tint; clamped to `0.0..=1.0` at the end.
#[must_use]
pub fn grade_pixel(r: f32, g: f32, b: f32, grade: &ColorGrade) -> (f32, f32, f32) {
    let grade = grade.clamped();
    let gain = grade.exposure.exp2() * grade.brightness;
    let (mut r, mut g, mut b) = (r * gain, g * gain, b * gain);
    let center = 128.0 / 255.0;
    let k = grade.contrast;
    r = (r - center) * k + center;
    g = (g - center) * k + center;
    b = (b - center) * k + center;
    let luma = 0.299 * r + 0.587 * g + 0.114 * b;
    let s = grade.saturation;
    r = luma + (r - luma) * s;
    g = luma + (g - luma) * s;
    b = luma + (b - luma) * s;
    let warm = grade.temperature * (60.0 / 255.0);
    r += warm;
    b -= warm;
    if grade.vibrance != 0.0 {
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let current = if max > 1e-6 { (max - min) / max } else { 0.0 };
        let boost = 1.0 + grade.vibrance * 0.5 * (1.0 - current.clamp(0.0, 1.0));
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        r = luma + (r - luma) * boost;
        g = luma + (g - luma) * boost;
        b = luma + (b - luma) * boost;
    }
    if grade.shadows != 0.0 {
        let w = 1.0 - smoothstep(0.0, 0.5, r);
        r += grade.shadows * 0.25 * w;
        let w = 1.0 - smoothstep(0.0, 0.5, g);
        g += grade.shadows * 0.25 * w;
        let w = 1.0 - smoothstep(0.0, 0.5, b);
        b += grade.shadows * 0.25 * w;
    }
    if grade.highlights != 0.0 {
        r += grade.highlights * 0.25 * smoothstep(0.5, 1.0, r);
        g += grade.highlights * 0.25 * smoothstep(0.5, 1.0, g);
        b += grade.highlights * 0.25 * smoothstep(0.5, 1.0, b);
    }
    if grade.whites != 0.0 {
        r += grade.whites * 0.15 * smoothstep(0.8, 1.0, r);
        g += grade.whites * 0.15 * smoothstep(0.8, 1.0, g);
        b += grade.whites * 0.15 * smoothstep(0.8, 1.0, b);
    }
    if grade.blacks != 0.0 {
        r -= grade.blacks * 0.15 * (1.0 - smoothstep(0.0, 0.2, r));
        g -= grade.blacks * 0.15 * (1.0 - smoothstep(0.0, 0.2, g));
        b -= grade.blacks * 0.15 * (1.0 - smoothstep(0.0, 0.2, b));
    }
    if grade.tint != 0.0 {
        r += grade.tint * 0.08;
        g -= grade.tint * 0.08;
    }
    (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
}

/// Apply [`grade_pixel`] to a whole BGRA byte buffer (alpha untouched).
/// Identity grades return immediately.
pub fn apply_grade_bgra(bytes: &mut [u8], grade: &ColorGrade) {
    if grade.is_identity() {
        return;
    }
    for px in bytes.chunks_exact_mut(4) {
        let (r, g, b) = grade_pixel(
            px[2] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[0] as f32 / 255.0,
            grade,
        );
        px[0] = (b * 255.0).round() as u8;
        px[1] = (g * 255.0).round() as u8;
        px[2] = (r * 255.0).round() as u8;
    }
}

/// One compositor input: a frame plus everything Phase 2 layers may
/// carry. `new` keeps the Phase 0 shape (identity transform/grade, no
/// LUT/mask/chroma/transition); `with_*` builders validate eagerly.
#[derive(Clone, Debug, PartialEq)]
pub struct CompositeLayer {
    pub frame: VideoFrame,
    pub blend: BlendMode,
    pub opacity: f32,
    pub transform: LayerTransform,
    pub grade: ColorGrade,
    pub lut: Option<Arc<Lut3d>>,
    pub mask: Option<MaskParams>,
    pub chroma: Option<ChromaKeyParams>,
    pub transition: Option<LayerTransition>,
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
            transform: LayerTransform::default(),
            grade: ColorGrade::default(),
            lut: None,
            mask: None,
            chroma: None,
            transition: None,
        })
    }

    pub fn with_transform(mut self, transform: LayerTransform) -> EngineResult<Self> {
        transform.validate()?;
        self.transform = transform;
        Ok(self)
    }

    pub fn with_grade(mut self, grade: ColorGrade) -> EngineResult<Self> {
        if !grade.is_valid() {
            return Err(EngineError::InvalidArgument(
                "color grade must be finite and in range",
            ));
        }
        self.grade = grade;
        Ok(self)
    }

    pub fn with_lut(mut self, lut: Arc<Lut3d>) -> EngineResult<Self> {
        lut.validate()?;
        self.lut = Some(lut);
        Ok(self)
    }

    pub fn with_mask(mut self, mask: MaskParams) -> EngineResult<Self> {
        mask.validate()?;
        self.mask = Some(mask);
        Ok(self)
    }

    pub fn with_chroma(mut self, chroma: ChromaKeyParams) -> EngineResult<Self> {
        chroma.validate()?;
        self.chroma = Some(chroma);
        Ok(self)
    }

    pub fn with_transition(mut self, transition: LayerTransition) -> EngineResult<Self> {
        transition.validate()?;
        self.transition = Some(transition);
        Ok(self)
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

    /// Composite, then apply a whole-frame adjustment grade. The default
    /// implementation grades on the CPU via [`apply_grade_bgra`]; GPU
    /// implementations override with a final shader pass over the same
    /// canonical [`grade_pixel`] math.
    fn composite_with_adjustment(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: &ColorGrade,
    ) -> EngineResult<VideoFrame> {
        let mut frame = self.composite(layers, canvas, at)?;
        apply_grade_bgra(&mut frame.bgra, adjustment);
        Ok(frame)
    }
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

    fn cube_text(rows: usize) -> String {
        let mut text = String::from(
            "# test lut\nTITLE \"tiny\"\nLUT_3D_SIZE 2\nDOMAIN_MIN 0.0 0.0 0.0\nDOMAIN_MAX 1.0 1.0 1.0\n",
        );
        for i in 0..rows {
            let v = i as f32 / 7.0;
            text.push_str(&format!("{v} {v} {v}\n"));
        }
        text
    }

    #[test]
    fn parse_cube_valid_and_strict() {
        let lut = parse_cube(&cube_text(8)).unwrap();
        assert_eq!(lut.size, 2);
        assert_eq!(lut.data.len(), 24);
        // Truncated table.
        assert!(parse_cube(&cube_text(7)).is_err());
        // Extra values.
        assert!(parse_cube(&cube_text(9)).is_err());
        // Missing size.
        assert!(parse_cube("0.0 0.0 0.0\n").is_err());
        // 1D LUTs rejected.
        assert!(parse_cube("LUT_1D_SIZE 2\n0.0 0.0 0.0\n").is_err());
        // Non-finite / non-numeric data.
        assert!(parse_cube("LUT_3D_SIZE 2\nNaN 0.0 0.0\n").is_err());
        // Unsupported keyword.
        assert!(parse_cube("LUT_3D_SIZE 2\nBOGUS 1\n").is_err());
        // Size bounds.
        assert!(parse_cube("LUT_3D_SIZE 1\n0.0 0.0 0.0\n").is_err());
        assert!(parse_cube("LUT_3D_SIZE 66\n").is_err());
        // Wrong row arity.
        assert!(parse_cube(&cube_text(8).replace("0 0 0", "0 0")).is_err());
    }

    #[test]
    fn layer_builders_validate() {
        let frame = VideoFrame::new(2, 2, MediaTime::ZERO, vec![0; 16]).unwrap();
        let layer = CompositeLayer::new(frame.clone(), BlendMode::Normal, 1.0).unwrap();
        assert_eq!(layer.transform, LayerTransform::default());
        assert!(layer.grade.is_identity());
        assert!(layer.lut.is_none() && layer.mask.is_none());

        let bad_transform = LayerTransform {
            scale_x: 0.0,
            ..Default::default()
        };
        assert!(layer.clone().with_transform(bad_transform).is_err());
        let cropped_out = LayerTransform {
            crop_left: 0.6,
            crop_right: 0.6,
            ..Default::default()
        };
        assert!(layer.clone().with_transform(cropped_out).is_err());

        let bad_grade = ColorGrade {
            exposure: f32::INFINITY,
            ..Default::default()
        };
        assert!(layer.clone().with_grade(bad_grade).is_err());

        let bad_lut = Arc::new(Lut3d {
            size: 2,
            data: vec![0.0; 3],
        });
        assert!(layer.clone().with_lut(bad_lut).is_err());

        let bad_mask = MaskParams {
            kind: MaskKind::Rect,
            cx: 0.5,
            cy: 0.5,
            half_w: 0.5,
            half_h: 0.5,
            rotation_deg: 0.0,
            feather: 2.0,
            invert: false,
        };
        assert!(layer.clone().with_mask(bad_mask).is_err());

        let bad_chroma = ChromaKeyParams {
            key_r: 0.0,
            key_g: 1.0,
            key_b: 0.0,
            similarity: 0.3,
            smoothness: 0.1,
            spill: f32::NAN,
        };
        assert!(layer.clone().with_chroma(bad_chroma).is_err());

        let bad_transition = LayerTransition {
            kind: TransitionType::Wipe,
            direction: TransitionDirection::Left,
            progress: 1.5,
        };
        assert!(layer.with_transition(bad_transition).is_err());
    }

    #[test]
    fn grade_pixel_canonical_math() {
        let identity = ColorGrade::default();
        assert_eq!(grade_pixel(0.25, 0.5, 0.75, &identity), (0.25, 0.5, 0.75));
        // Exposure +1 stop doubles (then clamps).
        let (r, _, _) = grade_pixel(
            0.25,
            0.0,
            0.0,
            &ColorGrade {
                exposure: 1.0,
                ..Default::default()
            },
        );
        assert!((r - 0.5).abs() < 1e-6, "r={r}");
        // Zero saturation collapses to luma.
        let (r, g, b) = grade_pixel(
            1.0,
            0.0,
            0.0,
            &ColorGrade {
                saturation: 0.0,
                ..Default::default()
            },
        );
        assert!((r - g).abs() < 1e-6 && (g - b).abs() < 1e-6);
        // Warm temperature lifts red, drops blue.
        let (r, _, b) = grade_pixel(
            0.5,
            0.5,
            0.5,
            &ColorGrade {
                temperature: 1.0,
                ..Default::default()
            },
        );
        assert!(r > 0.5 && b < 0.5);
        // Vibrance pushes a muted color away from its luma.
        let muted = (0.55, 0.5, 0.45);
        let plain = grade_pixel(
            muted.0,
            muted.1,
            muted.2,
            &ColorGrade {
                saturation: 1.5,
                ..Default::default()
            },
        );
        let vib = grade_pixel(
            muted.0,
            muted.1,
            muted.2,
            &ColorGrade {
                saturation: 1.5,
                vibrance: 1.0,
                ..Default::default()
            },
        );
        assert!(
            (vib.0 - vib.2).abs() > (plain.0 - plain.2).abs(),
            "vibrance must widen the spread: {plain:?} -> {vib:?}"
        );
        // Tint +1 (magenta): red up, green down.
        let (r, g, _) = grade_pixel(
            0.5,
            0.5,
            0.5,
            &ColorGrade {
                tint: 1.0,
                ..Default::default()
            },
        );
        assert!(r > 0.5 && g < 0.5);
        // Positive shadows lift near-black; identity blacks do not move it.
        let (r, _, _) = grade_pixel(
            0.02,
            0.02,
            0.02,
            &ColorGrade {
                shadows: 1.0,
                ..Default::default()
            },
        );
        assert!(r > 0.02, "shadow lift: {r}");
    }

    struct SolidCompositor;

    impl Compositor for SolidCompositor {
        fn composite(
            &self,
            _layers: &[CompositeLayer],
            canvas: CanvasSize,
            _at: MediaTime,
        ) -> EngineResult<VideoFrame> {
            let (w, h) = (canvas.width, canvas.height);
            VideoFrame::new(w, h, MediaTime::ZERO, vec![100, 100, 100, 255])
        }
    }

    #[test]
    fn adjustment_default_method_grades_bytes() {
        let compositor = SolidCompositor;
        let canvas = CanvasSize::new(1, 1).unwrap();
        let frame = compositor
            .composite_with_adjustment(
                &[],
                canvas,
                MediaTime::ZERO,
                &ColorGrade {
                    exposure: 1.0,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(frame.bgra, vec![200, 200, 200, 255]);
        let plain = compositor.composite(&[], canvas, MediaTime::ZERO).unwrap();
        assert_eq!(plain.bgra, vec![100, 100, 100, 255]);
    }

    #[test]
    fn scopes_accumulate_canonical_bins() {
        let mut scopes = Scopes::EMPTY;
        scopes.accumulate_bgra(&[0, 0, 255, 255], 0, 4); // pure red, top row
        assert_eq!(scopes.rgb_hist[0][255], 1);
        assert_eq!(scopes.rgb_hist[1][0], 1);
        assert_eq!(scopes.rgb_hist[2][0], 1);
        // Rec.601 luma of pure red = round(0.299*255) = 76.
        assert_eq!(scopes.luma_hist[76], 1);
        assert_eq!(scopes.waveform[(76 * 64) / 256][0], 1);
        let mut total = 0u32;
        for row in scopes.vectorscope {
            for cell in row {
                total += cell;
            }
        }
        assert_eq!(total, 1);
    }
}
