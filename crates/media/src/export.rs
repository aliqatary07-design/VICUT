//! Real MP4 export: a **pure** ffmpeg argv builder plus a runner with live
//! progress, cancellation, and atomic output.
//!
//! The graph is built from plain [`ExportSpec`] data in `i64` ticks — this
//! crate knows nothing about `vicut-core` documents. Callers (desktop/CLI)
//! translate their project/render-plan into a spec, resolving asset ids to
//! paths themselves.
//!
//! Child-process ffmpeg is deliberate (see crate docs): one ffmpeg process
//! owns decoding, filtering, encoding and muxing, so export stays fast and
//! free of C-FFI build friction. Input stream indices are tracked with a
//! dedicated counter — never derived from the argv length, because every
//! `-f lavfi -i …` input occupies several argv slots.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::ColorGrade;
use crate::TICKS_PER_SECOND;
use crate::error::{MediaError, bounded_stderr};
use crate::probe::{MediaInfo, probe_media};
use crate::process::MediaBinaries;
use crate::ticks_to_seconds;

/// Encode settings for the exported MP4.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSettings {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    /// ffmpeg video encoder name, e.g. `"libx264"`.
    pub video_codec: String,
    /// x264/x265 CRF (0–51); only emitted for those encoders.
    pub crf: u8,
    /// Encoder preset, e.g. `"medium"`; only emitted for x264/x265.
    pub preset: String,
    /// ffmpeg audio encoder name, e.g. `"aac"`.
    pub audio_codec: String,
    /// Audio bitrate in kbit/s; 0 omits `-b:a`.
    pub audio_bitrate_kbps: u32,
    pub sample_rate: u32,
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            width: 1920,
            height: 1080,
            fps_num: 30,
            fps_den: 1,
            video_codec: "libx264".to_string(),
            crf: 20,
            preset: "medium".to_string(),
            audio_codec: "aac".to_string(),
            audio_bitrate_kbps: 192,
            sample_rate: 48_000,
        }
    }
}

/// One-click export destination presets offered by the Export modal.
/// A preset only overrides [`ExportSettings`] fields (dimensions, CRF,
/// encoder preset, fixed frame rate where the destination demands one);
/// it never mutates the timeline project. `MatchProject` keeps the
/// project's own canvas and frame rate untouched.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExportPreset {
    /// YouTube landscape: 1920×1080 at the project frame rate, H.264
    /// high quality (CRF 18), AAC 192k.
    YouTube1080p,
    /// Reels/TikTok/Shorts: 1080×1920 at the project frame rate, H.264,
    /// AAC 192k.
    Reels916,
    /// Fast sharing: 1280×720 at a fixed 30 fps, H.264 CRF 28 on the
    /// `veryfast` encoder preset, AAC 192k.
    Lightweight720p,
    /// The project's own resolution and frame rate, default encoding.
    #[default]
    MatchProject,
}

impl ExportPreset {
    /// All presets in modal display order.
    #[must_use]
    pub fn all() -> [Self; 4] {
        [
            ExportPreset::YouTube1080p,
            ExportPreset::Reels916,
            ExportPreset::Lightweight720p,
            ExportPreset::MatchProject,
        ]
    }

    /// Human label for the preset card.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            ExportPreset::YouTube1080p => "YouTube 1080p",
            ExportPreset::Reels916 => "Reels / TikTok 9:16",
            ExportPreset::Lightweight720p => "Lightweight 720p",
            ExportPreset::MatchProject => "Match Project",
        }
    }

    /// Output dimensions for a project canvas (MatchProject passes the
    /// project size through; every preset size is even for yuv420p).
    #[must_use]
    pub const fn dimensions(self, project_width: u32, project_height: u32) -> (u32, u32) {
        match self {
            ExportPreset::YouTube1080p => (1920, 1080),
            ExportPreset::Reels916 => (1080, 1920),
            ExportPreset::Lightweight720p => (1280, 720),
            ExportPreset::MatchProject => (project_width, project_height),
        }
    }

    /// Apply this preset to base settings (built from the project),
    /// returning the effective settings. Frame rate stays the project's
    /// except for Lightweight720p, which pins 30/1 fps. Audio is always
    /// AAC 192k.
    #[must_use]
    pub fn apply(self, mut settings: ExportSettings) -> ExportSettings {
        let (width, height) = self.dimensions(settings.width, settings.height);
        settings.width = width;
        settings.height = height;
        settings.audio_codec = "aac".to_string();
        settings.audio_bitrate_kbps = 192;
        match self {
            ExportPreset::YouTube1080p => {
                settings.crf = 18;
                settings.preset = "medium".to_string();
            }
            ExportPreset::Reels916 => {
                settings.crf = 20;
                settings.preset = "medium".to_string();
            }
            ExportPreset::Lightweight720p => {
                settings.fps_num = 30;
                settings.fps_den = 1;
                settings.crf = 28;
                settings.preset = "veryfast".to_string();
            }
            ExportPreset::MatchProject => {}
        }
        settings
    }
}

/// One video layer instance on the export canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportVideoSegment {
    pub path: PathBuf,
    pub timeline_start_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    /// Playback speed; source consumption is `duration × speed`.
    pub speed: f64,
    /// Layer opacity, 0.0–1.0.
    pub opacity: f32,
    pub fade_in_ticks: i64,
    pub fade_out_ticks: i64,
    /// Lower composites first; higher overlays on top.
    pub z_index: i32,
    /// Per-clip colour grade (preview applies the same numbers in Rust).
    pub grade: Option<ColorGrade>,
    /// Transition entering this segment (render-plan extends the window by
    /// the core `d/2` handle before the cut).
    pub transition_in: Option<ExportTransition>,
    /// Transition leaving this segment (window ends after the cut).
    pub transition_out: Option<ExportTransition>,
}

/// Transition families mirrored from `vicut-core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    CrossDissolve,
    Fade,
    Wipe,
    Slide,
    Zoom,
    Blur,
}

/// Wipe/slide travel direction (left = reveals from the left edge).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionDirection {
    Left,
    Right,
    Up,
    Down,
}

/// One rendered transition window in ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportTransition {
    pub kind: TransitionKind,
    pub direction: TransitionDirection,
    pub duration_ticks: i64,
}

/// One text/title overlay burned in with `drawtext` (after compositing, so
/// titles always sit on top — matching the preview's overlay layer).
#[derive(Debug, Clone, PartialEq)]
pub struct ExportTextOverlay {
    pub text: String,
    pub font_file: PathBuf,
    /// Font size in export-canvas pixels.
    pub font_size_px: f32,
    /// `#RRGGBB` fill colour.
    pub color_hex: String,
    /// Anchor point as canvas fractions (`0.5, 0.5` = centre).
    pub position_x: f32,
    pub position_y: f32,
    /// Which point of the text box sits on the anchor (`0.5, 0.5` = centre).
    pub anchor_x: f32,
    pub anchor_y: f32,
    /// Optional background box (`#RRGGBB`).
    pub box_color: Option<String>,
    pub box_padding_px: f32,
    pub start_ticks: i64,
    pub end_ticks: i64,
}

/// One audio instance in the mix.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportAudioSegment {
    pub path: PathBuf,
    pub timeline_start_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    pub speed: f64,
    pub volume: f32,
    pub fade_in_ticks: i64,
    pub fade_out_ticks: i64,
}

/// Everything needed to render one MP4.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSpec {
    pub total_duration_ticks: i64,
    /// Canvas colour as `#RRGGBB` (bare `RRGGBB` also accepted; empty = black).
    pub background_hex: String,
    pub settings: ExportSettings,
    pub video_segments: Vec<ExportVideoSegment>,
    pub audio_segments: Vec<ExportAudioSegment>,
    /// Burned-in titles (rendered after the video composite).
    pub text_overlays: Vec<ExportTextOverlay>,
    pub output_path: PathBuf,
}

/// Progress snapshot parsed from ffmpeg's `-progress` stream.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportProgress {
    pub processed_ticks: i64,
    pub total_ticks: i64,
    pub fraction: f32,
    pub fps: Option<f32>,
}

fn invalid_export(reason: impl Into<String>) -> MediaError {
    MediaError::InvalidExport {
        reason: reason.into(),
    }
}

/// Format a tick count as ffmpeg seconds (`1.5`, `0`, `12.25`).
fn fmt_secs(ticks: i64) -> String {
    fmt_secs_f64(ticks_to_seconds(ticks))
}

fn fmt_secs_f64(seconds: f64) -> String {
    if seconds == 0.0 {
        return "0".to_string();
    }
    let s = format!("{seconds:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Format a filter numeric argument without trailing zeros.
fn fmt_num(value: f64) -> String {
    fmt_secs_f64(value)
}

/// `30` for 30/1, `30000/1001` otherwise — ffmpeg rate syntax.
fn fps_rate(settings: &ExportSettings) -> String {
    if settings.fps_den == 1 {
        settings.fps_num.to_string()
    } else {
        format!("{}/{}", settings.fps_num, settings.fps_den)
    }
}

/// Normalise `#RRGGBB` / `RRGGBB` to ffmpeg's `0xRRGGBB`.
fn normalize_background(hex: &str) -> Result<String, MediaError> {
    let raw = hex.trim();
    let digits = raw.strip_prefix('#').unwrap_or(raw);
    if digits.is_empty() {
        return Ok("0x000000".to_string());
    }
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("0x{}", digits.to_ascii_lowercase()))
    } else {
        Err(invalid_export(format!(
            "background_hex must be #RRGGBB, got {hex:?}"
        )))
    }
}

/// Decompose a speed into `atempo` factors, each within ffmpeg's
/// `[0.5, 2.0]` window (powers of two, so the product stays exact).
fn atempo_factors(speed: f64) -> Vec<f64> {
    let mut factors = Vec::new();
    let mut s = speed;
    while s > 2.0 {
        factors.push(2.0);
        s /= 2.0;
    }
    while s < 0.5 {
        factors.push(0.5);
        s /= 0.5;
    }
    factors.push(s);
    factors
}

fn validate_spec(spec: &ExportSpec) -> Result<String, MediaError> {
    if spec.total_duration_ticks <= 0 {
        return Err(invalid_export("total_duration_ticks must be positive"));
    }
    let st = &spec.settings;
    if st.width == 0 || st.height == 0 || st.width % 2 != 0 || st.height % 2 != 0 {
        return Err(invalid_export(format!(
            "width/height must be positive and even, got {}x{}",
            st.width, st.height
        )));
    }
    if st.fps_num == 0 || st.fps_den == 0 {
        return Err(invalid_export("fps_num/fps_den must be positive"));
    }
    if st.crf > 51 {
        return Err(invalid_export(format!("crf must be <= 51, got {}", st.crf)));
    }
    if st.sample_rate == 0 {
        return Err(invalid_export("sample_rate must be positive"));
    }
    let background = normalize_background(&spec.background_hex)?;
    for (i, seg) in spec.video_segments.iter().enumerate() {
        validate_segment(
            &seg.path,
            seg.timeline_start_ticks,
            seg.duration_ticks,
            seg.source_in_ticks,
            seg.speed,
            seg.fade_in_ticks,
            seg.fade_out_ticks,
            spec.total_duration_ticks,
            &format!("video segment {i}"),
        )?;
        if !seg.opacity.is_finite() || !(0.0..=1.0).contains(&seg.opacity) {
            return Err(invalid_export(format!(
                "video segment {i}: opacity must be within 0..=1"
            )));
        }
    }
    for (i, seg) in spec.audio_segments.iter().enumerate() {
        validate_segment(
            &seg.path,
            seg.timeline_start_ticks,
            seg.duration_ticks,
            seg.source_in_ticks,
            seg.speed,
            seg.fade_in_ticks,
            seg.fade_out_ticks,
            spec.total_duration_ticks,
            &format!("audio segment {i}"),
        )?;
        if !seg.volume.is_finite() || seg.volume < 0.0 {
            return Err(invalid_export(format!(
                "audio segment {i}: volume must be finite and >= 0"
            )));
        }
    }
    for (i, text) in spec.text_overlays.iter().enumerate() {
        let ok = !text.text.trim().is_empty()
            && !text.font_file.as_os_str().is_empty()
            && text.font_size_px.is_finite()
            && text.font_size_px > 0.0
            && text.position_x.is_finite()
            && text.position_y.is_finite()
            && text.anchor_x.is_finite()
            && text.anchor_y.is_finite()
            && text.box_padding_px.is_finite()
            && text.box_padding_px >= 0.0
            && text.start_ticks >= 0
            && text.end_ticks > text.start_ticks
            && text.end_ticks <= spec.total_duration_ticks;
        if !ok {
            return Err(invalid_export(format!(
                "text overlay {i}: text/font must be set, sizes finite, position within the timeline"
            )));
        }
        for (what, color) in [
            ("text color", text.color_hex.as_str()),
            ("box color", text.box_color.as_deref().unwrap_or("")),
        ] {
            if color.is_empty() && what == "box color" {
                continue;
            }
            let digits = color.trim().trim_start_matches('#');
            if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid_export(format!(
                    "text overlay {i}: {what} must be #RRGGBB, got {color:?}"
                )));
            }
        }
    }
    Ok(background)
}

#[allow(clippy::too_many_arguments)]
fn validate_segment(
    path: &Path,
    timeline_start: i64,
    duration: i64,
    source_in: i64,
    speed: f64,
    fade_in: i64,
    fade_out: i64,
    total: i64,
    what: &str,
) -> Result<(), MediaError> {
    if path.as_os_str().is_empty() {
        return Err(invalid_export(format!("{what}: path is empty")));
    }
    if timeline_start < 0 {
        return Err(invalid_export(format!("{what}: timeline_start_ticks < 0")));
    }
    if timeline_start >= total {
        return Err(invalid_export(format!(
            "{what}: timeline_start_ticks at/past total duration"
        )));
    }
    if duration <= 0 {
        return Err(invalid_export(format!(
            "{what}: duration_ticks must be positive"
        )));
    }
    if source_in < 0 {
        return Err(invalid_export(format!("{what}: source_in_ticks < 0")));
    }
    if !speed.is_finite() || speed <= 0.0 {
        return Err(invalid_export(format!(
            "{what}: speed must be positive and finite"
        )));
    }
    if fade_in < 0 || fade_out < 0 {
        return Err(invalid_export(format!("{what}: fades must be >= 0")));
    }
    Ok(())
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Default font for `drawtext` exports when the user has not configured one
/// in Settings. Checks the usual system font directories; returns `None`
/// when nothing usable exists (callers must surface that loudly, since a
/// text clip without a font cannot render).
pub fn default_font_path() -> Option<PathBuf> {
    if let Ok(env_font) = std::env::var("VICUT_FONT") {
        let candidate = PathBuf::from(env_font);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(windir) = std::env::var("WINDIR") {
        let fonts = PathBuf::from(windir).join("Fonts");
        candidates.push(fonts.join("segoeui.ttf"));
        candidates.push(fonts.join("arial.ttf"));
    }
    candidates.push(PathBuf::from(
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ));
    candidates.push(PathBuf::from("/Library/Fonts/Arial.ttf"));
    candidates.into_iter().find(|path| path.is_file())
}

/// `#RRGGBB` / `RRGGBB` → `0xRRGGBB` (drawtext/boxcolor syntax).
fn hex_to_ffmpeg(color: &str) -> String {
    let digits = color.trim().trim_start_matches('#');
    format!("0x{digits}")
}

/// Escape a value for a `drawtext` `text='…'` argument (the three specials
/// ffmpeg's filter parser treats as syntax, plus newlines flattened).
fn escape_drawtext(text: &str) -> String {
    text.replace('\r', " ")
        .replace('\n', " ")
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace(':', "\\:")
        .replace('%', "\\%")
}

/// Escape a Windows/Unix path for a filter argument (`:` is the filter
/// separator; backslashes become forward slashes before escaping).
fn escape_filter_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
}

/// FFmpeg equivalent of [`crate::grade::apply_color_grade`]: exposure and
/// brightness fold into `eq`'s additive brightness, contrast/saturation map
/// 1:1, temperature/tint/shadows/highlights ride `colorbalance`, whites/blacks
/// ride `curves`, and vibrance uses FFmpeg's `vibrance` filter.
fn grade_filters(grade: &ColorGrade) -> Vec<String> {
    let grade = grade.clamped();
    if grade.is_identity() {
        return Vec::new();
    }
    let gain = grade.exposure.exp2() * grade.brightness;
    let brightness = (gain - 1.0).clamp(-1.0, 1.0);
    let mut filters = vec![format!(
        "eq=brightness={}:contrast={}:saturation={}",
        fmt_num(brightness as f64),
        fmt_num(grade.contrast as f64),
        fmt_num(grade.saturation as f64)
    )];

    let mut cb_parts: Vec<String> = Vec::new();
    if grade.temperature.abs() > 1e-6 {
        let shift = (grade.temperature * 0.2) as f64;
        cb_parts.push(format!("rm={}:bm={}", fmt_num(shift), fmt_num(-shift)));
    }
    if grade.tint.abs() > 1e-6 {
        let shift = (-grade.tint * 0.2) as f64;
        cb_parts.push(format!("gm={}", fmt_num(shift)));
    }
    if grade.shadows.abs() > 1e-6 {
        let s = (grade.shadows * 0.35) as f64;
        let v = fmt_num(s);
        cb_parts.push(format!("rs={v}:gs={v}:bs={v}"));
    }
    if grade.highlights.abs() > 1e-6 {
        let h = (grade.highlights * 0.35) as f64;
        let v = fmt_num(h);
        cb_parts.push(format!("rh={v}:gh={v}:bh={v}"));
    }
    if !cb_parts.is_empty() {
        filters.push(format!("colorbalance={}", cb_parts.join(":")));
    }

    if grade.blacks.abs() > 1e-6 || grade.whites.abs() > 1e-6 {
        let x0 = ((-grade.blacks * 0.15).max(0.0)).min(0.45) as f64;
        let y0 = ((grade.blacks * 0.15).max(0.0)).min(0.45) as f64;
        let x1 = ((1.0 - grade.whites * 0.15).min(1.0)).max(0.55) as f64;
        let y1 = ((1.0 + grade.whites * 0.15).min(1.0)).max(0.55) as f64;
        filters.push(format!(
            "curves=master='{}/{} 0.5/0.5 {}/{}'",
            fmt_num(x0),
            fmt_num(y0),
            fmt_num(x1),
            fmt_num(y1)
        ));
    }

    if grade.vibrance.abs() > 1e-6 {
        filters.push(format!(
            "vibrance=intensity={}",
            fmt_num(grade.vibrance as f64)
        ));
    }

    filters
}

/// Timeline-aligned progress expression for a transition on this segment.
/// Segment timestamps are shifted to timeline time by `setpts`, so `t` is
/// absolute: progress runs 0→1 starting at the segment's timeline start.
fn transition_progress(start_ticks: i64, duration_ticks: i64) -> (String, String) {
    let duration = fmt_secs(duration_ticks.max(1));
    let start = fmt_secs(start_ticks.max(0));
    (
        duration.clone(),
        format!("clip((t-{start})/{duration},0,1)"),
    )
}

/// Build the complete ffmpeg argv (without the program name) that renders
/// `spec` to `target_path`. Pure: validation + string building only.
pub fn build_export_args(spec: &ExportSpec, target_path: &Path) -> Result<Vec<String>, MediaError> {
    let background = validate_spec(spec)?;
    let st = &spec.settings;
    let rate = fps_rate(st);
    let total_secs = fmt_secs(spec.total_duration_ticks);

    let mut args: Vec<String> = Vec::new();
    // CRITICAL: stream indices come from this counter, never from args.len()
    // (each lavfi input consumes several argv slots).
    let mut input_index: usize = 0;

    // Single opaque full-timeline segment with no overlays: the segment
    // chain can feed [vout] directly, skipping the full-res lavfi canvas
    // plus a scale/pad/overlay round-trip per frame.
    let single_fast = spec.video_segments.len() == 1
        && spec.text_overlays.is_empty()
        && spec.video_segments[0].opacity == 1.0
        && spec.video_segments[0].transition_in.is_none()
        && spec.video_segments[0].transition_out.is_none()
        && spec.video_segments[0].timeline_start_ticks == 0
        && spec.video_segments[0].duration_ticks == spec.total_duration_ticks;

    let mut video_inputs: Vec<usize> = Vec::with_capacity(spec.video_segments.len());
    for seg in &spec.video_segments {
        // Input seeking: ffmpeg lands on the keyframe at/before
        // source_in and discards to the exact timestamp itself,
        // instead of decoding the whole file prefix for `trim`.
        if seg.source_in_ticks > 0 {
            args.push("-ss".to_string());
            args.push(fmt_secs(seg.source_in_ticks));
        }
        args.push("-i".to_string());
        args.push(path_arg(&seg.path));
        video_inputs.push(input_index);
        input_index += 1;
    }
    let mut audio_inputs: Vec<usize> = Vec::with_capacity(spec.audio_segments.len());
    for seg in &spec.audio_segments {
        if seg.source_in_ticks > 0 {
            args.push("-ss".to_string());
            args.push(fmt_secs(seg.source_in_ticks));
        }
        args.push("-i".to_string());
        args.push(path_arg(&seg.path));
        audio_inputs.push(input_index);
        input_index += 1;
    }
    let canvas_index = input_index;
    if !single_fast {
        input_index += 1;
        args.push("-f".to_string());
        args.push("lavfi".to_string());
        args.push("-i".to_string());
        args.push(format!(
            "color=c={background}:s={}x{}:r={rate}:d={total_secs}",
            st.width, st.height
        ));
    }
    let silence_index = if spec.audio_segments.is_empty() {
        let idx = input_index;
        input_index += 1;
        args.push("-f".to_string());
        args.push("lavfi".to_string());
        args.push("-i".to_string());
        args.push(format!(
            "anullsrc=channel_layout=stereo:sample_rate={}:d={total_secs}",
            st.sample_rate
        ));
        Some(idx)
    } else {
        None
    };
    let _ = input_index;

    let mut graph: Vec<String> = Vec::new();
    if !single_fast {
        graph.push(format!("[{canvas_index}:v]setpts=PTS-STARTPTS[canvas]"));
    }

    // ---- video segments (processed in input order, composited in z order)
    for (i, seg) in spec.video_segments.iter().enumerate() {
        let idx = video_inputs[i];
        let src_end_secs =
            fmt_secs_f64(seg.duration_ticks as f64 * seg.speed / TICKS_PER_SECOND as f64);
        let mut chain = format!(
            "[{idx}:v]trim=start=0:end={src_end_secs},setpts=(PTS-STARTPTS)/{}+{}/TB,\
             scale={}:{}:flags=fast_bilinear:force_original_aspect_ratio=decrease,\
             pad={}:{}:(ow-iw)/2:(oh-ih)/2,fps={rate},format=rgba",
            fmt_num(seg.speed),
            fmt_secs(seg.timeline_start_ticks),
            st.width,
            st.height,
            st.width,
            st.height,
        );
        chain = chain.replace('\n', "").replace("             ", "");
        if let Some(grade) = &seg.grade {
            for filter in grade_filters(grade) {
                chain.push(',');
                chain.push_str(&filter);
            }
        }
        // `fade` compares against frame timestamps, which `setpts` shifted
        // to timeline time — every `st` below is timeline-based (verified
        // empirically: st=0 on an offset segment never fades).
        let fade_in = seg.fade_in_ticks.min(seg.duration_ticks);
        if fade_in > 0 {
            chain.push_str(&format!(
                ",fade=t=in:st={}:d={}",
                fmt_secs(seg.timeline_start_ticks),
                fmt_secs(fade_in)
            ));
        }
        let fade_out = seg.fade_out_ticks.min(seg.duration_ticks);
        if fade_out > 0 {
            let st_ticks = (seg.timeline_start_ticks + seg.duration_ticks - fade_out).max(0);
            chain.push_str(&format!(
                ",fade=t=out:st={}:d={}",
                fmt_secs(st_ticks),
                fmt_secs(fade_out)
            ));
        }
        if let Some(transition) = &seg.transition_in {
            let window = transition.duration_ticks.clamp(1, seg.duration_ticks);
            let (duration, progress) = transition_progress(seg.timeline_start_ticks, window);
            match transition.kind {
                TransitionKind::Wipe => match transition.direction {
                    TransitionDirection::Left => {
                        chain.push_str(&format!(",crop=w='iw*{progress}':h=ih:x=0:y=0"))
                    }
                    TransitionDirection::Right => chain.push_str(&format!(
                        ",crop=w='iw*{progress}':h=ih:x='iw-iw*{progress}':y=0"
                    )),
                    TransitionDirection::Up => chain.push_str(&format!(
                        ",crop=w=iw:h='ih*{progress}':x=0:y='ih-ih*{progress}'"
                    )),
                    TransitionDirection::Down => {
                        chain.push_str(&format!(",crop=w=iw:h='ih*{progress}':x=0:y=0"))
                    }
                },
                // Slide positions are applied on the overlay step; the
                // segment itself only needs a clean alpha.
                TransitionKind::Slide => {}
                // Zoom mirrors the preview engine exactly: scale grows
                // 0.7→1.0 around the centre (transparent pad) while
                // alpha runs 0.2→1. The alpha floor is a fade shifted
                // earlier by window/4 with duration ×1.25, which lands
                // on 0.2 at the window start and 1.0 at its end.
                TransitionKind::Zoom => {
                    let fade_st = (seg.timeline_start_ticks - window / 4).max(0);
                    chain.push_str(&format!(
                        ",scale=w='iw*(0.7+0.3*{progress})':h='ih*(0.7+0.3*{progress})':eval=frame:flags=fast_bilinear,pad={}:{}:(ow-iw)/2:(oh-ih)/2:color=0x00000000,fade=t=in:st={}:d={}:alpha=1",
                        st.width,
                        st.height,
                        fmt_secs(fade_st),
                        fmt_secs(window * 5 / 4)
                    ));
                }
                TransitionKind::CrossDissolve | TransitionKind::Fade | TransitionKind::Blur => {
                    chain.push_str(&format!(
                        ",fade=t=in:st={}:d={duration}:alpha=1",
                        fmt_secs(seg.timeline_start_ticks)
                    ))
                }
            }
        }
        if let Some(transition) = &seg.transition_out {
            let window = transition.duration_ticks.clamp(1, seg.duration_ticks);
            let (duration, _) = transition_progress(seg.timeline_start_ticks, window);
            match transition.kind {
                // Outgoing zoom mirrors the incoming one: scale grows
                // 1.0→1.3 (centre-cropped back to canvas) while alpha
                // runs 1→0.2 (fade stretched ×1.25 lands on 0.2 exactly
                // at the segment end).
                TransitionKind::Zoom => {
                    let start = (seg.timeline_start_ticks + seg.duration_ticks - window).max(0);
                    let (_, progress) = transition_progress(start, window);
                    chain.push_str(&format!(
                        ",scale=w='iw*(1+0.3*{progress})':h='ih*(1+0.3*{progress})':eval=frame:flags=fast_bilinear,crop=w={}:h={}:x='(iw-{})/2':y='(ih-{})/2',fade=t=out:st={}:d={}:alpha=1",
                        st.width,
                        st.height,
                        st.width,
                        st.height,
                        fmt_secs(start),
                        fmt_secs(window * 5 / 4)
                    ));
                }
                TransitionKind::CrossDissolve | TransitionKind::Fade | TransitionKind::Blur => {
                    let start = (seg.timeline_start_ticks + seg.duration_ticks - window).max(0);
                    chain.push_str(&format!(
                        ",fade=t=out:st={}:d={duration}:alpha=1",
                        fmt_secs(start)
                    ));
                }
                // Wipes/slides cover the outgoing clip; it stays opaque.
                TransitionKind::Wipe | TransitionKind::Slide => {}
            }
        }
        if seg.opacity < 1.0 {
            chain.push_str(&format!(
                ",colorchannelmixer=aa={}",
                fmt_num(seg.opacity as f64)
            ));
        }
        if single_fast {
            chain = chain.replace(",format=rgba", ",format=yuv420p");
            chain.push_str("[vout]");
        } else {
            chain.push_str(&format!("[vseg{i}]"));
        }
        graph.push(chain);
    }

    // Incoming slide/wipe overlays position themselves per direction.
    let overlay_pos: Vec<(String, String)> = spec
        .video_segments
        .iter()
        .map(|seg| {
            let Some(transition) = &seg.transition_in else {
                return ("0".to_string(), "0".to_string());
            };
            let window = transition.duration_ticks.clamp(1, seg.duration_ticks);
            let duration = fmt_secs(window);
            let progress = format!(
                "clip((t-{})/{duration},0,1)",
                fmt_secs(seg.timeline_start_ticks)
            );
            match (transition.kind, transition.direction) {
                (TransitionKind::Slide, TransitionDirection::Left) => {
                    (format!("main_w*(1-{progress})"), "0".to_string())
                }
                (TransitionKind::Slide, TransitionDirection::Right) => {
                    (format!("-main_w*(1-{progress})"), "0".to_string())
                }
                (TransitionKind::Slide, TransitionDirection::Up) => {
                    ("0".to_string(), format!("main_h*(1-{progress})"))
                }
                (TransitionKind::Slide, TransitionDirection::Down) => {
                    ("0".to_string(), format!("-main_h*(1-{progress})"))
                }
                (TransitionKind::Wipe, TransitionDirection::Right) => {
                    ("main_w-overlay_w".to_string(), "0".to_string())
                }
                (TransitionKind::Wipe, TransitionDirection::Up) => {
                    ("0".to_string(), "main_h-overlay_h".to_string())
                }
                _ => ("0".to_string(), "0".to_string()),
            }
        })
        .collect();

    // Composite lowest z first onto the canvas, then burn in titles.
    let mut order: Vec<usize> = (0..spec.video_segments.len()).collect();
    order.sort_by_key(|&i| (spec.video_segments[i].z_index, i));
    let mut tail = "format=yuv420p".to_string();
    for text in &spec.text_overlays {
        tail.push_str(&format!(
            ",drawtext=fontfile='{}':text='{}':fontsize={}:fontcolor={}:x={}-{}*text_w:y={}-{}*text_h:enable='between(t,{},{})'",
            escape_filter_path(&text.font_file),
            escape_drawtext(&text.text),
            fmt_num(text.font_size_px as f64),
            hex_to_ffmpeg(&text.color_hex),
            fmt_num(text.position_x as f64 * st.width as f64),
            fmt_num(text.anchor_x as f64),
            fmt_num(text.position_y as f64 * st.height as f64),
            fmt_num(text.anchor_y as f64),
            fmt_secs(text.start_ticks),
            fmt_secs(text.end_ticks),
        ));
        if let Some(color) = &text.box_color {
            tail.push_str(&format!(
                ":box=1:boxcolor={}@0.75:boxborderw={}",
                hex_to_ffmpeg(color),
                fmt_num(text.box_padding_px as f64)
            ));
        }
    }
    tail.push_str("[vout]");
    if single_fast {
        // The segment chain already terminated at [vout] above.
    } else if order.is_empty() {
        graph.push(format!("[canvas]{tail}"));
    } else {
        let mut prev = "canvas".to_string();
        let last_step = order.len() - 1;
        for (step, &vi) in order.iter().enumerate() {
            let (x, y) = &overlay_pos[vi];
            if step == last_step {
                graph.push(format!(
                    "[{prev}][vseg{vi}]overlay='{x}':'{y}':eof_action=pass,{tail}"
                ));
            } else {
                graph.push(format!(
                    "[{prev}][vseg{vi}]overlay='{x}':'{y}':eof_action=pass[cmp{step}]"
                ));
                prev = format!("cmp{step}");
            }
        }
    }

    // ---- audio segments
    for (i, seg) in spec.audio_segments.iter().enumerate() {
        let idx = audio_inputs[i];
        let src_end_secs =
            fmt_secs_f64(seg.duration_ticks as f64 * seg.speed / TICKS_PER_SECOND as f64);
        let mut chain = format!("[{idx}:a]atrim=start=0:end={src_end_secs},asetpts=PTS-STARTPTS");
        if seg.speed != 1.0 {
            for factor in atempo_factors(seg.speed) {
                chain.push_str(&format!(",atempo={}", fmt_num(factor)));
            }
        }
        if seg.volume != 1.0 {
            chain.push_str(&format!(",volume={}", fmt_num(seg.volume as f64)));
        }
        let fade_in = seg.fade_in_ticks.min(seg.duration_ticks);
        if fade_in > 0 {
            chain.push_str(&format!(",afade=t=in:st=0:d={}", fmt_secs(fade_in)));
        }
        let fade_out = seg.fade_out_ticks.min(seg.duration_ticks);
        if fade_out > 0 {
            let st_ticks = (seg.duration_ticks - fade_out).max(0);
            chain.push_str(&format!(
                ",afade=t=out:st={}:d={}",
                fmt_secs(st_ticks),
                fmt_secs(fade_out)
            ));
        }
        let delay_ms = (seg.timeline_start_ticks * 1_000 + TICKS_PER_SECOND / 2) / TICKS_PER_SECOND;
        if delay_ms > 0 {
            chain.push_str(&format!(",adelay={delay_ms}:all=1"));
        }
        chain.push_str(&format!("[aud{i}]"));
        graph.push(chain);
    }

    let stereo_tail = format!(
        "aresample={},aformat=sample_fmts=fltp:channel_layouts=stereo[aout]",
        st.sample_rate
    );
    match spec.audio_segments.len() {
        0 => {
            graph.push(format!(
                "[{}:a]aformat=sample_fmts=fltp:channel_layouts=stereo[aout]",
                silence_index.expect("silence input allocated when no audio segments")
            ));
        }
        1 => graph.push(format!("[aud0]{stereo_tail}")),
        n => {
            let labels: String = (0..n).map(|i| format!("[aud{i}]")).collect();
            graph.push(format!(
                "{labels}amix=inputs={n}:duration=longest:dropout_transition=0:normalize=0,{stereo_tail}"
            ));
        }
    }

    args.push("-filter_complex".to_string());
    args.push(graph.join(";"));

    args.push("-map".to_string());
    args.push("[vout]".to_string());
    args.push("-map".to_string());
    args.push("[aout]".to_string());
    args.push("-c:v".to_string());
    args.push(st.video_codec.clone());
    // Hardware encoders take different quality/speed vocabularies than
    // libx264: map the shared preset/crf settings onto each family's
    // closest equivalent (speed name and CRF are user-facing settings;
    // the translation stays here, next to argv construction).
    let codec_lower = st.video_codec.to_ascii_lowercase();
    if codec_lower == "h264_nvenc" || codec_lower == "hevc_nvenc" {
        let nvenc_preset = match st.preset.as_str() {
            "ultrafast" => "p1",
            "superfast" | "veryfast" => "p2",
            "faster" | "fast" => "p3",
            "slow" => "p6",
            "slower" | "veryslow" => "p7",
            other if other.starts_with('p') => other,
            _ => "p4",
        };
        args.push("-preset".to_string());
        args.push(nvenc_preset.to_string());
        args.push("-rc".to_string());
        args.push("vbr".to_string());
        args.push("-cq".to_string());
        args.push(st.crf.to_string());
        args.push("-b:v".to_string());
        args.push("0".to_string());
    } else if codec_lower == "h264_qsv" || codec_lower == "hevc_qsv" {
        let qsv_preset = match st.preset.as_str() {
            "ultrafast" | "superfast" | "veryfast" => "veryfast",
            "faster" | "fast" => "fast",
            "slow" | "slower" | "veryslow" => "slow",
            "medium" => "medium",
            other => other,
        };
        args.push("-preset".to_string());
        args.push(qsv_preset.to_string());
        args.push("-global_quality".to_string());
        args.push(st.crf.to_string());
    } else if codec_lower == "h264_amf" || codec_lower == "hevc_amf" {
        let amf_quality = match st.preset.as_str() {
            "ultrafast" | "superfast" | "veryfast" | "faster" => "speed",
            "slow" | "slower" | "veryslow" => "quality",
            _ => "balanced",
        };
        args.push("-quality".to_string());
        args.push(amf_quality.to_string());
        args.push("-rc".to_string());
        args.push("cqp".to_string());
        args.push("-qp_i".to_string());
        args.push(st.crf.to_string());
        args.push("-qp_p".to_string());
        args.push(st.crf.to_string());
    } else if st.video_codec.contains("264") || st.video_codec.contains("265") {
        args.push("-preset".to_string());
        args.push(st.preset.clone());
        args.push("-crf".to_string());
        args.push(st.crf.to_string());
    }
    args.push("-pix_fmt".to_string());
    args.push("yuv420p".to_string());
    args.push("-c:a".to_string());
    args.push(st.audio_codec.clone());
    if st.audio_bitrate_kbps > 0 {
        args.push("-b:a".to_string());
        args.push(format!("{}k", st.audio_bitrate_kbps));
    }
    args.push("-ar".to_string());
    args.push(st.sample_rate.to_string());
    args.push("-t".to_string());
    args.push(total_secs);
    args.push("-movflags".to_string());
    args.push("+faststart".to_string());
    args.push("-progress".to_string());
    args.push("pipe:2".to_string());
    args.push("-nostats".to_string());
    args.push(path_arg(target_path));
    Ok(args)
}

/// Sibling temp path for atomic export: `<stem>.tmp.mp4` next to the output.
fn temp_path_for(output: &Path) -> PathBuf {
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "export".to_string());
    match output.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(format!("{stem}.tmp.mp4")),
        _ => PathBuf::from(format!("{stem}.tmp.mp4")),
    }
}

/// Rename `src` over `dst`, replacing an existing destination (Windows
/// `fs::rename` refuses to overwrite).
fn rename_replace(src: &Path, dst: &Path) -> Result<(), MediaError> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(first) => {
            if dst.exists() {
                std::fs::remove_file(dst)?;
                std::fs::rename(src, dst).map_err(MediaError::Io)
            } else {
                Err(MediaError::Io(first))
            }
        }
    }
}

fn remove_quietly(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// RAII guard: a still-running ffmpeg child is killed and reaped when the
/// guard drops (cancel, error paths, or panic unwind), so no orphan
/// `ffmpeg.exe` processes survive. Killing an already-exited child is a
/// harmless no-op (`kill` errors are ignored, `wait` returns the status).
struct ChildGuard(std::process::Child);

impl ChildGuard {
    fn kill_and_wait(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

/// Progress event parsed from ffmpeg's `-progress pipe:2` stream on the
/// stderr-drain thread.
enum ExportTick {
    Progress { processed: i64, fps: Option<f32> },
    End,
}

/// H.264 hardware encoders probed in `ffmpeg -encoders` output, in
/// preference order for the `"auto"` export-encoder setting.
pub const HW_VIDEO_ENCODERS: [&str; 3] = ["h264_nvenc", "h264_qsv", "h264_amf"];

fn wants_hw_resolution(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "auto"
            | "nvenc"
            | "qsv"
            | "amf"
            | "h264_nvenc"
            | "hevc_nvenc"
            | "h264_qsv"
            | "hevc_qsv"
            | "h264_amf"
            | "hevc_amf"
    )
}

/// Hardware encoders actually present in this ffmpeg build. An empty
/// result (probe failure included) resolves to libx264 with a note at
/// the call site — never a silent substitution.
#[must_use]
pub fn available_hw_video_encoders(bins: &MediaBinaries) -> Vec<String> {
    match bins.ffmpeg_stdout(&crate::process::os_args(&["-hide_banner", "-encoders"])) {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out);
            [
                "h264_nvenc",
                "hevc_nvenc",
                "h264_qsv",
                "hevc_qsv",
                "h264_amf",
                "hevc_amf",
            ]
            .iter()
            .filter(|name| text.split_whitespace().any(|token| token == **name))
            .map(|name| (*name).to_string())
            .collect()
        }
        Err(_) => Vec::new(),
    }
}

/// Resolve a requested export encoder (`"auto"`, `"nvenc"`, explicit
/// ffmpeg names, or a software codec passed through unchanged) against
/// the probed hardware encoders. Returns the concrete ffmpeg encoder
/// name plus an optional human-readable note (auto choice or fallback
/// reason) for the caller to surface — the fallback is never silent.
#[must_use]
pub fn resolve_export_video_codec(
    requested: &str,
    available_hw: &[String],
) -> (String, Option<String>) {
    let has = |name: &str| available_hw.iter().any(|a| a == name);
    let fallback = |candidate: &str| {
        (
            "libx264".to_string(),
            Some(format!(
                "{candidate} unavailable in this ffmpeg build; fell back to libx264"
            )),
        )
    };
    match requested.trim().to_ascii_lowercase().as_str() {
        "auto" => match HW_VIDEO_ENCODERS.iter().find(|name| has(name)) {
            Some(hw) => ((*hw).to_string(), Some(format!("auto encoder: {hw}"))),
            None => (
                "libx264".to_string(),
                Some("auto encoder: no hardware encoder in this ffmpeg build; libx264".to_string()),
            ),
        },
        "nvenc" | "qsv" | "amf" => {
            let candidate = match requested.trim().to_ascii_lowercase().as_str() {
                "nvenc" => "h264_nvenc",
                "qsv" => "h264_qsv",
                _ => "h264_amf",
            };
            if has(candidate) {
                (candidate.to_string(), None)
            } else {
                fallback(candidate)
            }
        }
        hw @ ("h264_nvenc" | "hevc_nvenc" | "h264_qsv" | "hevc_qsv" | "h264_amf" | "hevc_amf") => {
            if has(hw) {
                (hw.to_string(), None)
            } else {
                fallback(hw)
            }
        }
        _ => (requested.to_string(), None),
    }
}

/// Spec-only gate for the stream-copy fast path: a single untouched
/// full-timeline segment that needs no compositing work. Returns false
/// without spawning any probe — the caller only probes the source when
/// this passes, so ordinary exports pay nothing.
fn stream_copy_shape(spec: &ExportSpec) -> bool {
    if spec.video_segments.len() != 1 || !spec.text_overlays.is_empty() {
        return false;
    }
    // Copy only targets the software-encode path; an effective hardware
    // encoder is already fast, and re-encoding was explicitly requested.
    if !spec.settings.video_codec.eq_ignore_ascii_case("libx264") {
        return false;
    }
    let seg = &spec.video_segments[0];
    // source_in > 0 is excluded: input-seek + copy can only land on a
    // keyframe, so the cut would be inaccurate.
    seg.source_in_ticks == 0
        && seg.timeline_start_ticks == 0
        && seg.duration_ticks == spec.total_duration_ticks
        && seg.speed == 1.0
        && seg.opacity == 1.0
        && seg.fade_in_ticks == 0
        && seg.fade_out_ticks == 0
        && seg.transition_in.is_none()
        && seg.transition_out.is_none()
        && seg.grade.as_ref().is_none_or(|g| g.is_identity())
}

/// Build stream-copy argv when `info` proves the source already matches
/// the requested output exactly (h264, same dimensions/frame rate, no
/// rotation, covers the full duration). Audio is copied only when it is
/// already AAC at the requested sample rate; otherwise just the audio is
/// re-encoded. With no audio segment, generated silence fills the track.
/// Returns `None` for any mismatch so the caller falls through to the
/// normal re-encode path.
fn build_stream_copy_args(
    spec: &ExportSpec,
    info: &MediaInfo,
    target_path: &Path,
) -> Option<Vec<String>> {
    if !stream_copy_shape(spec) {
        return None;
    }
    let st = &spec.settings;
    let seg = &spec.video_segments[0];
    let codec_ok = info
        .video_codec
        .as_deref()
        .is_some_and(|c| c.eq_ignore_ascii_case("h264"));
    // 50 ms tolerance for the probed duration (container rounding).
    let duration_ok = info.duration_ticks > 0
        && info.duration_ticks >= spec.total_duration_ticks - TICKS_PER_SECOND / 20;
    let fps_ok = info.fps_num > 0
        && info.fps_den > 0
        && u64::from(info.fps_num) * u64::from(st.fps_den)
            == u64::from(st.fps_num) * u64::from(info.fps_den);
    if !info.has_video
        || !codec_ok
        || info.width != st.width
        || info.height != st.height
        || !fps_ok
        || info.rotation != 0
        || !duration_ok
    {
        return None;
    }

    enum AudioMode {
        Copy,
        Encode,
        Silence,
    }
    let audio_mode = match spec.audio_segments.len() {
        0 => AudioMode::Silence,
        1 => {
            let a = &spec.audio_segments[0];
            let matches = a.path == seg.path
                && a.source_in_ticks == 0
                && a.timeline_start_ticks == 0
                && a.duration_ticks == spec.total_duration_ticks
                && a.speed == 1.0
                && a.volume == 1.0
                && a.fade_in_ticks == 0
                && a.fade_out_ticks == 0;
            if !matches || !info.has_audio {
                return None;
            }
            let aac_ok = info
                .audio_codec
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("aac"))
                && info.sample_rate == st.sample_rate;
            if aac_ok {
                AudioMode::Copy
            } else {
                AudioMode::Encode
            }
        }
        _ => return None,
    };

    let total_secs = fmt_secs(spec.total_duration_ticks);
    let mut args: Vec<String> = Vec::new();
    args.push("-i".to_string());
    args.push(path_arg(&seg.path));
    if matches!(audio_mode, AudioMode::Silence) {
        args.push("-f".to_string());
        args.push("lavfi".to_string());
        args.push("-i".to_string());
        args.push(format!(
            "anullsrc=channel_layout=stereo:sample_rate={}:d={total_secs}",
            st.sample_rate
        ));
    }
    args.push("-map".to_string());
    args.push("0:v:0".to_string());
    args.push("-map".to_string());
    match audio_mode {
        AudioMode::Silence => args.push("1:a".to_string()),
        _ => args.push("0:a:0".to_string()),
    }
    args.push("-c:v".to_string());
    args.push("copy".to_string());
    match audio_mode {
        AudioMode::Copy => {
            args.push("-c:a".to_string());
            args.push("copy".to_string());
        }
        AudioMode::Encode | AudioMode::Silence => {
            args.push("-c:a".to_string());
            args.push(st.audio_codec.clone());
            if st.audio_bitrate_kbps > 0 {
                args.push("-b:a".to_string());
                args.push(format!("{}k", st.audio_bitrate_kbps));
            }
            args.push("-ar".to_string());
            args.push(st.sample_rate.to_string());
        }
    }
    args.push("-t".to_string());
    args.push(total_secs);
    args.push("-movflags".to_string());
    args.push("+faststart".to_string());
    args.push("-progress".to_string());
    args.push("pipe:2".to_string());
    args.push("-nostats".to_string());
    args.push(path_arg(target_path));
    Some(args)
}

/// Render `spec` to `spec.output_path` via a child ffmpeg process.
///
/// Writes `<output stem>.tmp.mp4` beside the destination and atomically
/// renames it into place on success; the temp file is removed on failure
/// or cancellation (checked between stderr lines, `Ordering::Relaxed`).
/// Progress is reported from ffmpeg's `-progress pipe:2` stream.
pub fn run_export(
    bins: &MediaBinaries,
    spec: &ExportSpec,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(ExportProgress),
) -> Result<(), MediaError> {
    // Resolve "auto"/hardware encoder requests against this ffmpeg build
    // before spawning it; software requests skip the probe entirely. The
    // choice (or libx264 fallback) is logged, never silent.
    let resolved_spec;
    let effective_spec = if wants_hw_resolution(&spec.settings.video_codec) {
        let available = available_hw_video_encoders(bins);
        let (resolved, note) = resolve_export_video_codec(&spec.settings.video_codec, &available);
        if let Some(note) = &note {
            eprintln!("export encoder: {note}");
        }
        if resolved != spec.settings.video_codec {
            resolved_spec = {
                let mut cloned = spec.clone();
                cloned.settings.video_codec = resolved;
                cloned
            };
            &resolved_spec
        } else {
            spec
        }
    } else {
        spec
    };
    let temp = temp_path_for(&effective_spec.output_path);
    // Stream-copy fast path: when the single source segment already is
    // the exact output (codec/size/frame rate), copy packets instead of
    // decode+encode. Probe failures are logged and fall through to the
    // normal re-encode path — never a silent wrong result.
    let built = if stream_copy_shape(effective_spec) {
        let _background = validate_spec(effective_spec)?;
        let seg_path = effective_spec.video_segments[0].path.clone();
        match probe_media(bins, &seg_path) {
            Ok(info) => match build_stream_copy_args(effective_spec, &info, &temp) {
                Some(copied) => {
                    eprintln!("stream-copy: source h264 copied (re-encode skipped)");
                    copied
                }
                None => build_export_args(effective_spec, &temp)?,
            },
            Err(e) => {
                eprintln!("stream-copy probe failed ({e}); using re-encode path");
                build_export_args(effective_spec, &temp)?
            }
        }
    } else {
        build_export_args(effective_spec, &temp)?
    };
    if let Some(parent) = temp.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(MediaError::Io(e)),
    }

    let mut argv: Vec<OsString> = Vec::with_capacity(built.len() + 2);
    argv.push(OsString::from("-y"));
    argv.push(OsString::from("-nostdin"));
    argv.extend(built.into_iter().map(OsString::from));

    let mut cmd = Command::new(&bins.ffmpeg);
    cmd.args(&argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = ChildGuard(cmd.spawn().map_err(|e| MediaError::Spawn {
        tool: "ffmpeg",
        path: bins.ffmpeg.clone(),
        source: e,
    })?);

    if cancel.load(Ordering::Relaxed) {
        child.kill_and_wait();
        remove_quietly(&temp);
        return Err(MediaError::Cancelled);
    }

    let stderr = match child.0.stderr.take() {
        Some(s) => s,
        None => {
            child.kill_and_wait();
            remove_quietly(&temp);
            return Err(MediaError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                "ffmpeg stderr was not piped",
            )));
        }
    };

    let total = spec.total_duration_ticks;
    let emit = |processed: i64, fps: Option<f32>, on_progress: &mut dyn FnMut(ExportProgress)| {
        let fraction = if total > 0 {
            ((processed as f64 / total as f64).clamp(0.0, 1.0)) as f32
        } else {
            1.0
        };
        on_progress(ExportProgress {
            processed_ticks: processed,
            total_ticks: total,
            fraction,
            fps,
        });
    };

    // Drain stderr (which also carries `-progress pipe:2`) on a dedicated
    // OS thread: the pipe can never fill and stall ffmpeg, and the main
    // thread below polls the cancel flag on a timeout even if ffmpeg goes
    // quiet. The thread returns the last lines for error diagnostics.
    let (tx, rx) = std::sync::mpsc::channel::<ExportTick>();
    let reader = std::thread::spawn(move || {
        let mut tail: VecDeque<String> = VecDeque::with_capacity(40);
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut processed: i64;
        let mut fps: Option<f32> = None;
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("out_time_us=") {
                if let Ok(us) = rest.trim().parse::<i64>() {
                    processed = us.saturating_mul(TICKS_PER_SECOND) / 1_000_000;
                    if tx.send(ExportTick::Progress { processed, fps }).is_err() {
                        break;
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("fps=") {
                if let Ok(v) = rest.trim().parse::<f32>() {
                    fps = Some(v);
                }
            } else if trimmed == "progress=end" {
                processed = total;
                let _ = tx.send(ExportTick::Progress { processed, fps });
                let _ = tx.send(ExportTick::End);
            }
            tail.push_back(line.clone());
            if tail.len() > 40 {
                tail.pop_front();
            }
        }
        tail
    });

    let mut fps: Option<f32> = None;
    let mut end_emitted = false;
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(ExportTick::Progress {
                processed,
                fps: tick_fps,
            }) => {
                fps = tick_fps.or(fps);
                emit(processed, fps, &mut on_progress);
            }
            Ok(ExportTick::End) => {
                end_emitted = true;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if cancel.load(Ordering::Relaxed) {
            child.kill_and_wait();
            let _ = reader.join();
            remove_quietly(&temp);
            return Err(MediaError::Cancelled);
        }
    }
    let tail = reader.join().unwrap_or_default();

    let status = match child.0.wait() {
        Ok(s) => s,
        Err(e) => {
            remove_quietly(&temp);
            return Err(MediaError::Io(e));
        }
    };
    if !status.success() {
        remove_quietly(&temp);
        return Err(MediaError::CommandFailed {
            tool: "ffmpeg",
            status: status.to_string(),
            stderr: bounded_stderr(&tail.iter().cloned().collect::<Vec<_>>().join("\n")),
        });
    }

    rename_replace(&temp, &spec.output_path).map_err(|e| {
        remove_quietly(&temp);
        e
    })?;
    if !end_emitted {
        emit(total, fps, &mut on_progress);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::probe_media;
    use std::cell::RefCell;
    use std::process::Command;

    const fn sec(s: i64) -> i64 {
        s * TICKS_PER_SECOND
    }

    fn settings() -> ExportSettings {
        ExportSettings {
            width: 64,
            height: 48,
            fps_num: 10,
            fps_den: 1,
            preset: "ultrafast".to_string(),
            ..ExportSettings::default()
        }
    }

    fn video(path: &str, start: i64, dur: i64) -> ExportVideoSegment {
        ExportVideoSegment {
            path: PathBuf::from(path),
            timeline_start_ticks: sec(start),
            duration_ticks: sec(dur),
            source_in_ticks: 0,
            speed: 1.0,
            opacity: 1.0,
            fade_in_ticks: 0,
            fade_out_ticks: 0,
            z_index: 0,
            grade: None,
            transition_in: None,
            transition_out: None,
        }
    }

    fn audio(path: &str, start: i64, dur: i64) -> ExportAudioSegment {
        ExportAudioSegment {
            path: PathBuf::from(path),
            timeline_start_ticks: sec(start),
            duration_ticks: sec(dur),
            source_in_ticks: 0,
            speed: 1.0,
            volume: 1.0,
            fade_in_ticks: 0,
            fade_out_ticks: 0,
        }
    }

    fn spec() -> ExportSpec {
        ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#112233".to_string(),
            settings: settings(),
            video_segments: vec![video("a.mp4", 0, 2), video("b.mp4", 2, 2)],
            audio_segments: vec![audio("a.mp4", 0, 2)],
            text_overlays: Vec::new(),
            output_path: PathBuf::from("out.mp4"),
        }
    }

    fn graph_of(args: &[String]) -> &str {
        let pos = args.iter().position(|a| a == "-filter_complex").unwrap();
        &args[pos + 1]
    }

    #[test]
    fn stream_indices_are_tracked_not_argv_positions() {
        let args = build_export_args(&spec(), Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        // 2 video inputs (0,1), 1 audio input (2), canvas lavfi input (3).
        assert!(g.contains("[0:v]trim=start=0:end=2"), "{g}");
        assert!(g.contains("[1:v]trim=start=0:end=2"), "{g}");
        assert!(g.contains("[2:a]atrim=start=0:end=2"), "{g}");
        assert!(g.contains("[3:v]setpts=PTS-STARTPTS[canvas]"), "{g}");
        assert!(
            args.iter()
                .any(|a| a == "color=c=0x112233:s=64x48:r=10:d=4"),
            "canvas lavfi input missing: {args:?}"
        );
        assert!(g.contains("overlay='0':'0':eof_action=pass"), "{g}");
        // Output flags.
        let joined = args.join(" ");
        for needle in [
            "-movflags +faststart",
            "-progress pipe:2",
            "-nostats",
            "-pix_fmt yuv420p",
        ] {
            assert!(joined.contains(needle), "missing {needle} in {joined}");
        }
    }

    #[test]
    fn overlays_compose_in_z_order() {
        let mut s = spec();
        s.video_segments[0].z_index = 5; // first input composites LAST (on top)
        let args = build_export_args(&s, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        let first = g.find("[canvas][vseg1]overlay").unwrap();
        let second = g.find("[cmp0][vseg0]overlay").unwrap();
        assert!(first < second, "{g}");
    }

    #[test]
    fn atempo_chains_outside_half_to_double() {
        let mut s = spec();
        s.audio_segments[0].speed = 4.0;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("atempo=2,atempo=2"), "{g}");

        s.audio_segments[0].speed = 0.25;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("atempo=0.5,atempo=0.5"), "{g}");

        s.audio_segments[0].speed = 1.5;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("atempo=1.5"), "{g}");
        assert!(!g.contains("atempo=1.5,atempo"), "{g}");
    }

    #[test]
    fn speed_scales_source_consumption_and_fades_apply() {
        let mut s = spec();
        s.video_segments[0].speed = 2.0;
        s.video_segments[0].source_in_ticks = sec(1);
        let args = build_export_args(&s, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args).to_string();
        // Input seeking (-ss before -i) replaces decode-and-discard trim.
        assert!(g.contains("[0:v]trim=start=0:end=4"), "{g}");
        assert!(
            args.windows(3)
                .any(|w| w[0] == "-ss" && w[1] == "1" && w[2] == "-i"),
            "input seek missing: {args:?}"
        );
        assert!(g.contains("setpts=(PTS-STARTPTS)/2+0/TB"), "{g}");

        let mut s = spec();
        s.video_segments[0].fade_in_ticks = sec(1) / 2;
        s.video_segments[0].fade_out_ticks = sec(1) / 2;
        s.video_segments[0].opacity = 0.5;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("fade=t=in:st=0:d=0.5"), "{g}");
        assert!(g.contains("fade=t=out:st=1.5:d=0.5"), "{g}");
        assert!(g.contains("colorchannelmixer=aa=0.5"), "{g}");

        // Single full-timeline opaque segment: no canvas, no overlay.
        let mut s = spec();
        s.video_segments.truncate(1);
        s.video_segments[0].duration_ticks = s.total_duration_ticks;
        let args = build_export_args(&s, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args).to_string();
        assert!(!g.contains("overlay"), "{g}");
        assert!(g.contains("format=yuv420p[vout]"), "{g}");
        assert!(
            !args.iter().any(|a| a.starts_with("color=c=")),
            "canvas input should be skipped: {args:?}"
        );
    }

    #[test]
    fn no_audio_segments_uses_silence_canvas() {
        let mut s = spec();
        s.audio_segments.clear();
        let args = build_export_args(&s, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        assert!(
            args.iter()
                .any(|a| a.starts_with("anullsrc=channel_layout=stereo")),
            "silence lavfi input missing: {args:?}"
        );
        assert!(g.contains("[3:a]aformat="), "{g}");
        assert!(!g.contains("amix="), "{g}");
        assert!(g.contains("channel_layouts=stereo[aout]"), "{g}");
    }

    #[test]
    fn validation_rejects_bad_specs() {
        let mut s = spec();
        s.settings.width = 63; // odd
        assert!(matches!(
            build_export_args(&s, Path::new("o.mp4")),
            Err(MediaError::InvalidExport { .. })
        ));

        let mut s = spec();
        s.total_duration_ticks = 0;
        assert!(matches!(
            build_export_args(&s, Path::new("o.mp4")),
            Err(MediaError::InvalidExport { .. })
        ));

        let mut s = spec();
        s.video_segments[0].speed = 0.0;
        assert!(matches!(
            build_export_args(&s, Path::new("o.mp4")),
            Err(MediaError::InvalidExport { .. })
        ));
    }

    fn gen_clip(ffmpeg: &Path, color: &str, tone: u32, dur: i64, size: &str, out: &Path) {
        let status = Command::new(ffmpeg)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s={size}:r=10:d={dur}"),
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={tone}:sample_rate=48000:d={dur}"),
                "-map",
                "0:v",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-map",
                "1:a",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(out)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("spawn ffmpeg fixture");
        assert!(status.success(), "fixture generation failed for {out:?}");
    }

    #[test]
    fn end_to_end_export_with_progress_and_probe() {
        let bins = match MediaBinaries::discover() {
            Ok(b) => b,
            Err(_) => return, // no ffmpeg on this machine — skip like other integration tests
        };
        let dir = std::env::temp_dir().join(format!("vicut_export_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.mp4");
        let b = dir.join("b.mp4");
        gen_clip(&bins.ffmpeg, "red", 440, 2, "64x48", &a);
        gen_clip(&bins.ffmpeg, "blue", 660, 2, "48x32", &b);

        let out = dir.join("exported.mp4");
        let mut overlay = video(a.to_str().unwrap(), 1, 1);
        overlay.z_index = 5;
        overlay.opacity = 0.5;
        let sp = ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#000000".to_string(),
            settings: settings(),
            video_segments: vec![
                video(a.to_str().unwrap(), 0, 2),
                video(b.to_str().unwrap(), 2, 2),
                overlay,
            ],
            audio_segments: vec![
                audio(a.to_str().unwrap(), 0, 2),
                audio(b.to_str().unwrap(), 2, 2),
            ],
            text_overlays: Vec::new(),
            output_path: out.clone(),
        };

        let cancel = AtomicBool::new(false);
        let seen: RefCell<Vec<ExportProgress>> = RefCell::new(Vec::new());
        run_export(&bins, &sp, &cancel, |p| seen.borrow_mut().push(p))
            .expect("export should succeed");

        assert!(out.is_file(), "output mp4 missing");
        assert!(!dir.join("exported.tmp.mp4").exists(), "temp file leaked");

        let progress = seen.borrow();
        assert!(!progress.is_empty(), "no progress callbacks fired");
        assert_eq!(progress.last().unwrap().total_ticks, sec(4));
        assert!(
            progress.last().unwrap().fraction >= 0.99,
            "final fraction {:?}",
            progress.last()
        );
        drop(progress);

        let info = probe_media(&bins, &out).expect("probe exported mp4");
        assert!(info.has_video && info.has_audio, "{info:?}");
        assert_eq!((info.width, info.height), (64, 48), "{info:?}");
        assert_eq!(info.video_codec.as_deref(), Some("h264"), "{info:?}");
        assert_eq!(info.audio_codec.as_deref(), Some("aac"), "{info:?}");
        let drift = (info.duration_ticks - sec(4)).abs();
        assert!(
            drift <= sec(4) / 10,
            "duration drift {drift} ticks: {info:?}"
        );

        // Cancellation: pre-set flag -> Cancelled, no output, no temp.
        let out2 = dir.join("cancelled.mp4");
        let mut sp2 = sp.clone();
        sp2.output_path = out2.clone();
        let cancel2 = AtomicBool::new(true);
        let res = run_export(&bins, &sp2, &cancel2, |_| {});
        assert!(matches!(res, Err(MediaError::Cancelled)), "{res:?}");
        assert!(!out2.exists());
        assert!(!dir.join("cancelled.tmp.mp4").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Regression guard for the export hang: a multi-clip video+audio
    /// export must finish (with progress callbacks) inside a hard 20s
    /// timeout — a stalled ffmpeg fails CI immediately instead of hanging.
    #[test]
    fn export_completes_within_hard_timeout() {
        let bins = match MediaBinaries::discover() {
            Ok(b) => b,
            Err(_) => return, // no ffmpeg on this machine — skip
        };
        let dir = std::env::temp_dir().join(format!("vicut_export_timeout_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.mp4");
        let b = dir.join("b.mp4");
        gen_clip(&bins.ffmpeg, "red", 440, 2, "64x48", &a);
        gen_clip(&bins.ffmpeg, "green", 330, 2, "64x48", &b);

        let out = dir.join("timeout.mp4");
        let sp = ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#101010".to_string(),
            settings: settings(),
            video_segments: vec![
                video(a.to_str().unwrap(), 0, 2),
                video(b.to_str().unwrap(), 2, 2),
            ],
            audio_segments: vec![
                audio(a.to_str().unwrap(), 0, 2),
                audio(b.to_str().unwrap(), 2, 2),
            ],
            text_overlays: Vec::new(),
            output_path: out.clone(),
        };

        let (tx, rx) = std::sync::mpsc::channel();
        let bins2 = bins.clone();
        let sp2 = sp.clone();
        std::thread::spawn(move || {
            let cancel = AtomicBool::new(false);
            let mut ticks = 0usize;
            let res = run_export(&bins2, &sp2, &cancel, |_p| ticks += 1);
            let _ = tx.send((res, ticks));
        });
        let (res, ticks) = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("export must complete within 20s (no hang)");
        res.expect("timed export should succeed");
        assert!(ticks > 0, "progress callbacks must fire");
        assert!(out.is_file(), "output mp4 missing");
        assert!(!dir.join("timeout.tmp.mp4").exists(), "temp file leaked");

        let info = probe_media(&bins, &out).expect("probe timed export");
        assert!(info.has_video && info.has_audio, "{info:?}");
        let drift = (info.duration_ticks - sec(4)).abs();
        assert!(drift <= sec(4) / 10, "duration drift {drift}: {info:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn grade_seg() -> ExportVideoSegment {
        let mut seg = video("a.mp4", 0, 2);
        seg.grade = Some(ColorGrade {
            exposure: 0.5,
            brightness: 1.2,
            contrast: 1.1,
            saturation: 0.6,
            temperature: 0.5,
            ..Default::default()
        });
        seg.transition_in = Some(ExportTransition {
            kind: TransitionKind::Wipe,
            direction: TransitionDirection::Left,
            duration_ticks: sec(1),
        });
        seg
    }

    #[test]
    fn export_presets_resolve_dimensions_crf_and_fps() {
        let base = ExportSettings {
            width: 640,
            height: 360,
            fps_num: 24,
            fps_den: 1,
            ..ExportSettings::default()
        };

        let youtube = ExportPreset::YouTube1080p.apply(base.clone());
        assert_eq!((youtube.width, youtube.height), (1920, 1080));
        assert_eq!(
            (youtube.fps_num, youtube.fps_den),
            (24, 1),
            "project fps kept"
        );
        assert_eq!(youtube.crf, 18);
        assert_eq!(youtube.video_codec, "libx264");
        assert_eq!(youtube.audio_codec, "aac");
        assert_eq!(youtube.audio_bitrate_kbps, 192);

        let reels = ExportPreset::Reels916.apply(base.clone());
        assert_eq!((reels.width, reels.height), (1080, 1920));
        assert_eq!((reels.fps_num, reels.fps_den), (24, 1));
        assert_eq!(reels.crf, 20);

        let light = ExportPreset::Lightweight720p.apply(base.clone());
        assert_eq!((light.width, light.height), (1280, 720));
        assert_eq!(
            (light.fps_num, light.fps_den),
            (30, 1),
            "lightweight pins 30fps"
        );
        assert_eq!(light.crf, 28);
        assert_eq!(light.preset, "veryfast");

        let matched = ExportPreset::MatchProject.apply(base.clone());
        assert_eq!(matched, base, "match-project leaves settings untouched");

        for preset in ExportPreset::all() {
            let (w, h) = preset.dimensions(640, 360);
            assert_eq!((w % 2, h % 2), (0, 0), "{preset:?} dims must be even");
            assert!(!preset.label().is_empty());
        }
        assert_eq!(ExportPreset::default(), ExportPreset::MatchProject);

        // Hardware encoder argv vocabularies (preset/crf translated).
        for (codec, needles) in [
            ("h264_nvenc", vec!["-preset p2", "-rc vbr", "-cq 20"]),
            ("h264_qsv", vec!["-preset veryfast", "-global_quality 20"]),
            ("h264_amf", vec!["-quality speed", "-rc cqp", "-qp_i 20"]),
        ] {
            let mut sp = spec();
            sp.settings.video_codec = codec.to_string();
            sp.settings.preset = "veryfast".to_string();
            let joined = build_export_args(&sp, Path::new("out.mp4"))
                .unwrap()
                .join(" ");
            for needle in needles {
                assert!(
                    joined.contains(needle),
                    "{codec} missing {needle} in {joined}"
                );
            }
        }

        // Encoder resolution: auto picks nvenc>qsv>amf, unavailable
        // hardware falls back to libx264 with a note, software passes through.
        let avail = |names: &[&str]| names.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(
            resolve_export_video_codec("auto", &avail(&["h264_amf", "h264_nvenc"])).0,
            "h264_nvenc"
        );
        assert_eq!(
            resolve_export_video_codec("auto", &avail(&["h264_amf"])).0,
            "h264_amf"
        );
        let (codec, note) = resolve_export_video_codec("auto", &avail(&[]));
        assert_eq!(codec, "libx264");
        assert!(note.expect("fallback note").contains("libx264"));
        let (codec, note) = resolve_export_video_codec("h264_qsv", &avail(&["h264_nvenc"]));
        assert_eq!(codec, "libx264");
        assert!(note.expect("fallback note").contains("h264_qsv"));
        assert_eq!(
            resolve_export_video_codec("nvenc", &avail(&["h264_nvenc"])),
            ("h264_nvenc".to_string(), None)
        );
        assert_eq!(
            resolve_export_video_codec("libx264", &avail(&[])),
            ("libx264".to_string(), None)
        );
    }

    #[test]
    fn zoom_export_uses_scale_and_offset_fades() {
        let mut sp = spec();
        let zoom = |dur: i64| ExportTransition {
            kind: TransitionKind::Zoom,
            direction: TransitionDirection::Left,
            duration_ticks: dur,
        };
        sp.video_segments[0].transition_out = Some(zoom(sec(1)));
        sp.video_segments[1].transition_in = Some(zoom(sec(1)));
        let args = build_export_args(&sp, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        // Incoming: centre scale 0.7→1.0 over the window starting at t=2,
        // transparent pad, alpha floor 0.2 via a fade shifted 0.25s early
        // and stretched ×1.25.
        assert!(
            g.contains("scale=w='iw*(0.7+0.3*clip((t-2)/1,0,1))'"),
            "{g}"
        );
        assert!(
            g.contains("pad=64:48:(ow-iw)/2:(oh-ih)/2:color=0x00000000"),
            "{g}"
        );
        assert!(g.contains("fade=t=in:st=1.75:d=1.25:alpha=1"), "{g}");
        // Outgoing: centre scale 1.0→1.3 cropped back to canvas, alpha
        // lands on 0.2 at the segment end (t=2).
        assert!(g.contains("scale=w='iw*(1+0.3*clip((t-1)/1,0,1))'"), "{g}");
        assert!(
            g.contains("crop=w=64:h=48:x='(iw-64)/2':y='(ih-48)/2'"),
            "{g}"
        );
        assert!(g.contains("fade=t=out:st=1:d=1.25:alpha=1"), "{g}");
        // The old plain-fade placeholder for a 1s zoom-in is gone.
        assert!(!g.contains("fade=t=in:st=2:d=1:alpha=1"), "{g}");
    }

    #[test]
    fn graph_carries_grade_wipe_and_drawtext() {
        let mut sp = spec();
        sp.video_segments = vec![grade_seg(), video("b.mp4", 2, 2)];
        sp.video_segments[1].transition_in = Some(ExportTransition {
            kind: TransitionKind::Slide,
            direction: TransitionDirection::Left,
            duration_ticks: sec(1),
        });
        sp.text_overlays = vec![ExportTextOverlay {
            text: "Hello: VICUT".to_string(),
            font_file: PathBuf::from(r"C:\Windows\Fonts\segoeui.ttf"),
            font_size_px: 24.0,
            color_hex: "#ffffff".to_string(),
            position_x: 0.5,
            position_y: 0.88,
            anchor_x: 0.5,
            anchor_y: 1.0,
            box_color: Some("#000000".to_string()),
            box_padding_px: 10.0,
            start_ticks: sec(1),
            end_ticks: sec(3),
        }];
        let args = build_export_args(&sp, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        // Grade: exposure+brightness fold into eq brightness gain.
        assert!(g.contains("eq=brightness=0.697"), "eq gain: {g}");
        assert!(g.contains("contrast=1.1"), "{g}");
        assert!(g.contains("saturation=0.6"), "{g}");
        assert!(g.contains("colorbalance=rm=0.1:bm=-0.1"), "{g}");
        // Wipe crops the incoming segment; slide moves its overlay.
        assert!(g.contains("crop=w='iw*clip"), "wipe crop: {g}");
        assert!(g.contains("[vseg1]overlay='main_w*(1-clip"), "slide: {g}");
        // drawtext escapes ':' in the payload and windows the title.
        assert!(
            g.contains("drawtext=fontfile='C\\:/Windows/Fonts/segoeui.ttf'"),
            "font path: {g}"
        );
        assert!(g.contains("text='Hello\\: VICUT'"), "escaped text: {g}");
        assert!(g.contains("enable='between(t,1,3)'"), "window: {g}");
        assert!(
            g.contains("box=1:boxcolor=0x000000@0.75:boxborderw=10"),
            "{g}"
        );
        assert!(g.contains("[vout]"), "{g}");
    }

    #[test]
    fn invalid_text_overlay_is_rejected() {
        let mut sp = spec();
        sp.text_overlays = vec![ExportTextOverlay {
            text: "  ".to_string(),
            font_file: PathBuf::from("font.ttf"),
            font_size_px: 24.0,
            color_hex: "#ffffff".to_string(),
            position_x: 0.5,
            position_y: 0.5,
            anchor_x: 0.5,
            anchor_y: 0.5,
            box_color: None,
            box_padding_px: 0.0,
            start_ticks: 0,
            end_ticks: sec(1),
        }];
        assert!(build_export_args(&sp, Path::new("out.mp4")).is_err());
    }

    /// End-to-end: grade + wipe + slide + burned-in title export to a
    /// valid timed MP4. Skipped without ffmpeg or a system font.
    #[test]
    fn export_with_grade_transition_and_text() {
        let bins = match MediaBinaries::discover() {
            Ok(b) => b,
            Err(_) => return,
        };
        let font = PathBuf::from(r"C:\Windows\Fonts\segoeui.ttf");
        if !font.is_file() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("vicut_export_m5_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.mp4");
        let b = dir.join("b.mp4");
        gen_clip(&bins.ffmpeg, "red", 440, 2, "64x48", &a);
        gen_clip(&bins.ffmpeg, "blue", 660, 2, "64x48", &b);

        let mut first = video(a.to_str().unwrap(), 0, 2);
        first.grade = Some(ColorGrade {
            exposure: 0.3,
            brightness: 1.1,
            contrast: 1.05,
            saturation: 1.2,
            temperature: -0.4,
            ..Default::default()
        });
        let mut second = video(b.to_str().unwrap(), 2, 2);
        second.transition_in = Some(ExportTransition {
            kind: TransitionKind::Slide,
            direction: TransitionDirection::Left,
            duration_ticks: sec(1),
        });
        let out = dir.join("m5.mp4");
        let sp = ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#000000".to_string(),
            settings: settings(),
            video_segments: vec![first, second],
            audio_segments: vec![
                audio(a.to_str().unwrap(), 0, 2),
                audio(b.to_str().unwrap(), 2, 2),
            ],
            text_overlays: vec![ExportTextOverlay {
                text: "VICUT Title".to_string(),
                font_file: font,
                font_size_px: 16.0,
                color_hex: "#ffffff".to_string(),
                position_x: 0.5,
                position_y: 0.85,
                anchor_x: 0.5,
                anchor_y: 0.5,
                box_color: Some("#111111".to_string()),
                box_padding_px: 4.0,
                start_ticks: 0,
                end_ticks: sec(4),
            }],
            output_path: out.clone(),
        };
        let cancel = AtomicBool::new(false);
        run_export(&bins, &sp, &cancel, |_| {}).expect("M5 export should succeed");
        assert!(out.is_file(), "output mp4 missing");
        let info = probe_media(&bins, &out).expect("probe M5 export");
        assert!(info.has_video && info.has_audio, "{info:?}");
        let drift = (info.duration_ticks - sec(4)).abs();
        assert!(drift <= sec(4) / 10, "duration drift {drift}: {info:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn grade_filters_emits_tonal_and_vibrance_chains() {
        let grade = ColorGrade {
            tint: 0.5,
            shadows: -0.4,
            highlights: 0.4,
            blacks: 0.2,
            whites: -0.2,
            vibrance: 0.6,
            ..Default::default()
        };
        let joined = grade_filters(&grade).join(",");
        assert!(joined.contains("colorbalance="), "{joined}");
        assert!(joined.contains("gm=-0.1"), "{joined}");
        assert!(joined.contains("rs=-0.14:gs=-0.14:bs=-0.14"), "{joined}");
        assert!(joined.contains("rh=0.14:gh=0.14:bh=0.14"), "{joined}");
        assert!(joined.contains("curves=master="), "{joined}");
        assert!(joined.contains("vibrance=intensity=0.6"), "{joined}");
    }

    fn single_spec() -> ExportSpec {
        ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#000000".to_string(),
            settings: settings(),
            video_segments: vec![video("a.mp4", 0, 4)],
            audio_segments: vec![audio("a.mp4", 0, 4)],
            text_overlays: Vec::new(),
            output_path: PathBuf::from("out.mp4"),
        }
    }

    fn matching_info() -> MediaInfo {
        MediaInfo {
            duration_ticks: sec(4),
            width: 64,
            height: 48,
            fps_num: 10,
            fps_den: 1,
            rotation: 0,
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            has_video: true,
            has_audio: true,
            channels: 2,
            sample_rate: 48_000,
        }
    }

    #[test]
    fn stream_copy_copies_matching_h264_and_aac() {
        let args = build_stream_copy_args(&single_spec(), &matching_info(), Path::new("out.mp4"))
            .expect("matching source must be copy-eligible");
        let joined = args.join(" ");
        for needle in ["-map 0:v:0", "-map 0:a:0", "-c:v copy", "-c:a copy"] {
            assert!(joined.contains(needle), "missing {needle} in {joined}");
        }
        assert!(!args.iter().any(|a| a == "-filter_complex"), "{joined}");
        assert!(!args.iter().any(|a| a == "-pix_fmt"), "{joined}");
        assert!(!args.iter().any(|a| a == "-ss"), "{joined}");
    }

    #[test]
    fn stream_copy_reencodes_only_non_aac_audio() {
        let mut info = matching_info();
        info.audio_codec = Some("mp3".to_string());
        let args = build_stream_copy_args(&single_spec(), &info, Path::new("out.mp4"))
            .expect("video copy stays eligible when only audio re-encodes");
        let joined = args.join(" ");
        assert!(joined.contains("-c:v copy"), "{joined}");
        assert!(joined.contains("-c:a aac"), "{joined}");
        assert!(joined.contains("-ar 48000"), "{joined}");
        assert!(!joined.contains("-c:a copy"), "{joined}");
    }

    #[test]
    fn stream_copy_uses_silence_without_audio_segment() {
        let mut sp = single_spec();
        sp.audio_segments.clear();
        let mut info = matching_info();
        info.has_audio = false;
        info.audio_codec = None;
        let args = build_stream_copy_args(&sp, &info, Path::new("out.mp4"))
            .expect("silent source must be copy-eligible");
        let joined = args.join(" ");
        assert!(
            joined.contains("anullsrc=channel_layout=stereo"),
            "{joined}"
        );
        assert!(joined.contains("-map 1:a"), "{joined}");
        assert!(joined.contains("-c:v copy"), "{joined}");
    }

    #[test]
    fn stream_copy_rejects_mismatched_sources_and_specs() {
        let target = Path::new("out.mp4");
        // hevc source
        let mut info = matching_info();
        info.video_codec = Some("hevc".to_string());
        assert!(build_stream_copy_args(&single_spec(), &info, target).is_none());
        // fps mismatch
        let mut info = matching_info();
        info.fps_num = 30;
        assert!(build_stream_copy_args(&single_spec(), &info, target).is_none());
        // rotation
        let mut info = matching_info();
        info.rotation = 90;
        assert!(build_stream_copy_args(&single_spec(), &info, target).is_none());
        // trimmed source (source_in > 0) can never be exact with copy
        let mut sp = single_spec();
        sp.video_segments[0].source_in_ticks = sec(1);
        assert!(build_stream_copy_args(&sp, &matching_info(), target).is_none());
        // non-identity grade needs re-encode
        let mut sp = single_spec();
        sp.video_segments[0].grade = Some(ColorGrade {
            brightness: 1.2,
            ..Default::default()
        });
        assert!(build_stream_copy_args(&sp, &matching_info(), target).is_none());
        // hardware encoder request skips copy
        let mut sp = single_spec();
        sp.settings.video_codec = "h264_nvenc".to_string();
        assert!(build_stream_copy_args(&sp, &matching_info(), target).is_none());
    }

    #[test]
    fn end_to_end_stream_copy_export_probes_h264_aac() {
        let bins = match MediaBinaries::discover() {
            Ok(b) => b,
            Err(_) => return,
        };
        let dir = std::env::temp_dir().join(format!("vicut_copy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.mp4");
        gen_clip(&bins.ffmpeg, "blue", 440, 2, "64x48", &src);
        let out = dir.join("copy.mp4");
        let sp = ExportSpec {
            total_duration_ticks: sec(2),
            background_hex: "#000000".to_string(),
            settings: settings(),
            video_segments: vec![video(src.to_str().unwrap(), 0, 2)],
            audio_segments: vec![audio(src.to_str().unwrap(), 0, 2)],
            text_overlays: Vec::new(),
            output_path: out.clone(),
        };
        let cancel = AtomicBool::new(false);
        run_export(&bins, &sp, &cancel, |_| {}).expect("stream-copy export should succeed");
        let info = probe_media(&bins, &out).expect("probe stream-copy output");
        assert_eq!(info.video_codec.as_deref(), Some("h264"), "{info:?}");
        assert_eq!(info.audio_codec.as_deref(), Some("aac"), "{info:?}");
        assert_eq!((info.width, info.height), (64, 48), "{info:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
