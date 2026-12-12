//! Desktop editor state — the functional twin of the web store.
//!
//! [`EditorState`] owns the shared document ([`vicut_core::Project`], exactly
//! like the web store owns its TS mirror) plus the session bin, transport,
//! selection, undo history, and the [`DocExtras`] sidecar.
//!
//! Rules (same as web):
//! - document mutations are single journal entries (one undo per op);
//! - bin/playhead/selection work is never journaled;
//! - every mutation keeps the extras sidecar keyed by clip/track id, so
//!   web-only payloads survive desktop edits;
//! - failures are loud (`Err(String)`), never silent.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext, AsyncApp, Context, Focusable, RenderImage, WeakEntity};
use image::{Frame as ImageFrame, ImageBuffer};
use vicut_core::{FrameRate, MediaTime, Project, TrackKind, ValidationError};
use vicut_media::{
    AudioCache, AudioMixSegment, AutoFrameSource, BoundedFrameCache, DecodedAudio, FrameKey,
    FrameSource, MediaBinaries, MediaInfo, decode_audio_range_auto, mix_audio_window,
    open_playback_stream,
};

use crate::audio::DesktopAudioEngine;
use crate::components::TextInput;
use crate::media::{self, DesktopAsset, ImportFailure, MediaKind};
use crate::preview_model::{LayerStatus, PreviewFrame, PreviewLayer, compose_preview};
use crate::project_file::{self, DocExtras, LoadedProject, ProjectFileError};
use crate::render_plan::{RenderPlan, build_render_plan, render_plan_to_edl, render_plan_to_json};
use crate::settings::AppSettings;
use crate::timeline_state::{TimelineState, project_duration_ticks};

/// Undo depth (matches the web history cap policy of "plenty, not infinite").
const HISTORY_CAP: usize = 100;

/// Preview decode width comes from Settings > Performance
/// (`preview_resolution`); the monitor letterboxes via `ObjectFit::Contain`.

/// Live playback mix rate (matches the MP4 export default sample rate).
const AUDIO_SAMPLE_RATE: u32 = 48_000;

/// Byte budget for decoded-audio caching (~5.5 minutes of stereo f32 at
/// 48 kHz), so scrubbing/replaying rarely re-decodes.
const AUDIO_CACHE_BYTES: usize = 128 * 1024 * 1024;

/// How far ahead of the playhead each live mix is rendered (120 seconds in
/// ticks at 120_000 ticks/second).
/// Live playback chunk length (10 seconds): small enough for instant
/// starts and low RAM, large enough that prefetching the next chunk
/// while the current one plays is never audible.
const AUDIO_CHUNK_TICKS: i64 = 10 * 120_000;

/// Prefetch the next chunk when the playhead is within this distance of
/// the buffered chunk's end (2 seconds of decode headroom).
const AUDIO_PREFETCH_TICKS: i64 = 2 * 120_000;

/// One open sequential playback stream plus the index of the next
/// frame to hand out (0-based from its open tick).
struct StreamState {
    stream: vicut_media::PlaybackStream,
    next_index: u64,
}

/// Identity of the currently open sequential stream. `source_tick` is
/// the source timestamp its first frame corresponds to, so the pump can
/// detect timeline cuts/retimes (source time no longer advancing 1:1
/// with the playhead) and reopen instead of showing unrelated frames.
#[derive(Clone, PartialEq, Eq)]
struct StreamKey {
    path: PathBuf,
    tick: i64,
    source_tick: i64,
    rev: u64,
}

/// Text preset inserted by the Browser Text tab (core style presets with
/// starter copy the Inspector cycler can rotate through).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextPresetKind {
    Title,
    LowerThird,
    Subtitle,
}

impl TextPresetKind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            TextPresetKind::Title => "Title",
            TextPresetKind::LowerThird => "Lower Third",
            TextPresetKind::Subtitle => "Subtitle",
        }
    }
}

/// Live MP4 export handle: cancellation flag, progress atomics, and the
/// finished result, shared between the export thread, the UI poller, and
/// the cancel action.
pub(crate) struct ExportState {
    cancel: Arc<AtomicBool>,
    processed_ticks: Arc<AtomicI64>,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<(), String>>>>,
    total_ticks: i64,
    output_path: PathBuf,
}

/// Transform fields scrub-dragged in the Inspector (Phase 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransformField {
    X,
    Y,
    Scale,
    Rotation,
    Opacity,
}

/// One numeric inspector value that can be scrub-dragged (live preview,
/// one undo checkpoint on mouse-up), reset with a right-click, or typed
/// exactly with a double-click.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ScrubTarget {
    Transform {
        track: String,
        clip: String,
        field: TransformField,
    },
    Grade {
        track: String,
        clip: String,
        field: &'static str,
    },
    Volume {
        track: String,
        clip: String,
    },
    Speed {
        track: String,
        clip: String,
    },
    TransitionDuration {
        track: String,
        at_ticks: i64,
    },
}

/// Which fixed TextInput a commit/cancel belongs to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TextSubmitTarget {
    ProjectName,
    MarkerLabel(String),
    TextClip { track: String, clip: String },
    Palette,
    Scrub(ScrubTarget),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GizmoMode {
    Move,
    Scale,
    Rotate,
}

/// Right-click context menu target (rendered by the shell overlay).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContextMenu {
    Clip { track: String, clip: String },
    Track { track: String },
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneKind {
    Browser,
    Inspector,
    Timeline,
}

/// One in-flight pointer drag. Moves mutate the document live inside a
/// transaction (see `begin_drag_transaction`); mouse-up commits exactly
/// one undo checkpoint, Escape/abort restores the pre-drag snapshot.
enum ActiveDrag {
    Scrub {
        target: ScrubTarget,
        start_x: f32,
        start_value: f64,
    },
    Gizmo {
        track: String,
        clip: String,
        mode: GizmoMode,
        start_x: f32,
        start_y: f32,
        orig_x: f32,
        orig_y: f32,
        orig_scale_x: f32,
        orig_scale_y: f32,
        orig_uniform: f32,
        orig_rotation: f32,
        start_angle: f64,
    },
    Pane {
        kind: PaneKind,
        start_x: f32,
        start_y: f32,
        start_value: f32,
    },
}

/// The whole editable session: document + bin + transport + history.
pub struct EditorState {
    pub project: Project,
    pub extras: DocExtras,
    pub assets: Vec<DesktopAsset>,
    pub timeline: TimelineState,
    pub playing: bool,
    pub file_path: Option<PathBuf>,
    pub dirty: bool,
    pub status: String,
    /// Revision counter bumped on every project/asset mutation; keys the
    /// decoded preview frame so stale decodes can be discarded.
    pub rev: u64,
    /// Last decoded preview frame: (playhead tick, rev, GPU image).
    pub preview_image: Option<(i64, u64, Arc<RenderImage>)>,
    /// Canvas size of the last composited preview frame (for the HUD).
    pub preview_canvas_size: (u32, u32),
    /// Previous preview image awaiting `drop_image` on the next frame
    /// (keeps sprite-atlas entries from leaking).
    /// Superseded preview images awaiting `drop_image` on the next
    /// frame (keeps the GPU sprite atlas from filling during playback).
    pub prev_frames_to_drop: Vec<Arc<RenderImage>>,
    /// Persistent sequential playback stream (single plain layer fast
    /// path): opened once at a playhead, frames pop from its bounded
    /// ring buffer per tick instead of spawning ffmpeg per frame.
    video_stream: Option<Arc<Mutex<StreamState>>>,
    /// Identity of `video_stream` (asset, open playhead/source tick, rev).
    video_stream_key: Option<StreamKey>,
    /// When the playback pump last ran; the next pump advances the
    /// playhead by the real elapsed time (vsync cadence, not a fixed dt).
    last_playback_at: Option<Instant>,
    pub preview_decode_pending: bool,
    /// Lazily created decode source (native-first; FFmpeg discovery
    /// happens on first use only for the fallback path).
    preview_source: Option<Arc<Mutex<AutoFrameSource>>>,
    preview_cache: Arc<Mutex<BoundedFrameCache>>,
    /// Decoder that served the latest preview frame ("Native (Media
    /// Foundation)" or "FFmpeg fallback"); shown in Settings > Media.
    pub decode_engine_active: String,
    /// Background proxy transcode manager (created lazily on the first
    /// video import when FFmpeg is available). Proxies are offline
    /// accelerators only — never on the playback path.
    proxy_manager: Option<Arc<vicut_media::ProxyManager>>,
    /// Lazily initialized GPU compositor cell (initialized on the first
    /// background preview composite; `None` inside = init failed and the
    /// CPU reference compositor serves, labelled in Settings).
    gpu_compositor: Arc<std::sync::OnceLock<Result<Arc<vicut_gpu::WgpuCompositor>, String>>>,
    /// Compositor that served the latest preview frame ("wgpu (...)" or
    /// "Reference (CPU)"); shown in Settings > Media.
    pub gpu_engine_active: String,
    /// Latest video scopes from the compositor (only populated while
    /// `settings.scopes_enabled`); rendered by the preview scopes panel.
    pub scopes: Option<Arc<vicut_engine_api::Scopes>>,
    /// Cached scopes-panel image + the scopes Arc it was drawn from
    /// (regenerated only when the Arc changes, never per render()).
    pub scopes_image_cache: Option<(usize, Arc<gpui::RenderImage>)>,
    /// Phase 3: a TextInput owns keyboard focus; global editing
    /// shortcuts stand down while typing.
    pub text_input_focused: bool,
    pub show_palette: bool,
    pub palette_input_focused: bool,
    pub context_menu: Option<ContextMenu>,
    /// Marker being renamed inline in the timeline header, if any.
    pub editing_marker: Option<String>,
    /// Monitor window rect (x, y, w, h in px) captured by the preview
    /// panel each frame; gizmo hit-testing converts through it.
    pub monitor_rect: (f32, f32, f32, f32),
    project_name_input: gpui::Entity<TextInput>,
    marker_label_input: gpui::Entity<TextInput>,
    text_clip_input: gpui::Entity<TextInput>,
    palette_input: gpui::Entity<TextInput>,
    scrub_input: gpui::Entity<TextInput>,
    text_target: TextSubmitTarget,
    drag_base: Option<(Project, DocExtras)>,
    active_drag: Option<ActiveDrag>,
    pub export_state: Option<ExportState>,
    /// Whether the Export modal overlay is visible.
    pub show_export_modal: bool,
    /// Preset selected in the Export modal (settings override only; the
    /// project canvas/fps are never mutated by an export choice).
    pub export_preset: vicut_media::ExportPreset,
    /// Output path chosen in the Export modal (seeded from Settings'
    /// default export dir + project name when the modal opens).
    pub export_output_path: Option<PathBuf>,
    /// Outcome of the last finished export: `Ok(path)` on success,
    /// `Err(message)` on failure/cancel. Drives the modal's completion
    /// banner with its Open Output Folder action.
    pub export_outcome: Option<Result<PathBuf, String>>,
    /// Live audio output (vicut-audio cpal engine, MasterClock-synced);
    /// inert with no output device.
    pub audio_engine: DesktopAudioEngine,
    /// Decoded-PCM memo shared with background mix tasks.
    pub audio_cache: Arc<Mutex<AudioCache>>,
    /// Playback generation: bumped on every stop/restart so mixes decoded
    /// for a stale playhead are discarded instead of playing late.
    pub audio_gen: u64,
    /// Buffered audio chunk window `[audio_chunk_start, audio_chunk_end)`
    /// currently queued in the engine sink. `i64::MIN` when nothing is
    /// buffered (stopped, or an explicit seek invalidated the chunk).
    audio_chunk_start: i64,
    audio_chunk_end: i64,
    /// A fresh-chunk decode is in flight (coalesces ticker calls).
    audio_start_pending: bool,
    /// A next-chunk prefetch decode is in flight.
    audio_prefetch_pending: bool,
    /// FFmpeg engine download (Settings → Engine) in flight.
    pub engine_download_pending: bool,
    /// Dismiss state for the missing-FFmpeg banner under the header.
    pub ffmpeg_banner_dismissed: bool,
    /// Persisted application settings (`settings.json`).
    pub settings: AppSettings,
    /// Whether the Settings modal overlay is visible.
    pub show_settings: bool,
    /// Active Settings modal tab (0 General, 1 Performance, 2 Engine, 3 Appearance).
    pub settings_tab: usize,
    /// FFmpeg discovery/version status for the Engine tab + missing banner.
    pub ffmpeg_status: String,
    /// Browser panel tab (0 Media, 1 Text, 2 Transitions, 3 Effects, 4 Audio).
    pub left_tab: usize,
    /// Inspector tab (0 Video, 1 Audio, 2 Effects, 3 Project).
    pub inspector_tab: usize,
    /// Loop playback at the timeline end instead of stopping.
    pub loop_playback: bool,
    /// Last autosave instant (the UI ticker drives `maybe_autosave`).
    last_autosave: Instant,
    /// Latched preview-decode failure keyed by (playhead tick, rev): stops
    /// the render loop from re-spawning FFmpeg every frame for a frame that
    /// cannot decode, and drives the monitor's error text.
    pub preview_error: Option<(i64, u64, String)>,
    /// Document snapshot at the last save/open. `dirty` is recomputed
    /// against it on undo/redo, so returning to the saved state clears the
    /// unsaved dot instead of leaving it stuck on.
    saved_snapshot: Option<(Project, DocExtras)>,
    past: Vec<(Project, DocExtras)>,
    future: Vec<(Project, DocExtras)>,
    id_counter: u64,
}

/// How a decoded audio window is queued into the engine.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AudioQueueMode {
    /// Replace the sink with a fresh chunk at the playhead.
    Replace,
    /// Append behind the currently playing chunk (prefetch).
    Append,
}

/// What the transport ticker must do about audio on this tick. Pure
/// logic so the no-restart-storm guarantee is unit-testable without GPUI:
/// normal forward ticks inside the buffered chunk do NOTHING.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioAction {
    /// Buffered chunk covers the playhead (or a decode is in flight).
    None,
    /// Playhead left the buffered chunk: decode a fresh chunk there.
    StartChunk,
    /// Playhead nears the chunk end: prefetch + append the next chunk.
    PrefetchNext,
}

fn audio_action(
    playhead: i64,
    chunk_start: i64,
    chunk_end: i64,
    start_pending: bool,
    prefetch_pending: bool,
) -> AudioAction {
    if start_pending {
        return AudioAction::None;
    }
    if playhead < chunk_start || playhead >= chunk_end {
        return AudioAction::StartChunk;
    }
    if !prefetch_pending && playhead >= chunk_end - AUDIO_PREFETCH_TICKS {
        return AudioAction::PrefetchNext;
    }
    AudioAction::None
}

/// Source-tick span `[start, end)` of `path` that timeline window
/// `[window_start, window_end)` actually reads across its segments
/// (speed-scaled), so range decodes fetch only what playback needs.
fn needed_source_range(
    segments: &[AudioMixSegment],
    path: &Path,
    window_start: i64,
    window_end: i64,
) -> (i64, i64) {
    let mut start = i64::MAX;
    let mut end = i64::MIN;
    for seg in segments.iter().filter(|s| s.path == path) {
        let seg_end = seg.timeline_start_ticks + seg.duration_ticks;
        let ov_start = window_start.max(seg.timeline_start_ticks);
        let ov_end = window_end.min(seg_end);
        if ov_start >= ov_end {
            continue;
        }
        let at = |t: i64| -> i64 {
            (seg.source_in_ticks as f64 + (t - seg.timeline_start_ticks) as f64 * seg.speed).floor()
                as i64
        };
        start = start.min(at(ov_start));
        end = end.max(at(ov_end));
    }
    if start == i64::MAX {
        let clamped = window_start.max(0);
        return (clamped, clamped);
    }
    (start.max(0), end.max(0))
}

/// Sequential-stream frame index for `tick`, relative to the stream's
/// open tick. Rounding keeps fractional process frame rates (29.97,
/// 23.976) aligned frame-for-frame with the playhead grid.
/// Copy a core color grade into the media engine's mirror type.
fn media_grade(grade: &vicut_core::ColorGrade) -> vicut_media::ColorGrade {
    vicut_media::ColorGrade {
        exposure: grade.exposure,
        brightness: grade.brightness,
        contrast: grade.contrast,
        saturation: grade.saturation,
        temperature: grade.temperature,
        highlights: grade.highlights,
        shadows: grade.shadows,
        whites: grade.whites,
        blacks: grade.blacks,
        vibrance: grade.vibrance,
        tint: grade.tint,
    }
}

fn stream_frame_index(open_tick: i64, tick: i64, ticks_per_frame: i64) -> u64 {
    let tpf = ticks_per_frame.max(1) as f64;
    (((tick - open_tick) as f64) / tpf)
        .round()
        .clamp(0.0, u64::MAX as f64) as u64
}

/// PowerShell-driven engine bootstrap (Windows-only): download the BtbN
/// static ffmpeg zip, extract `ffmpeg.exe`, and install it to
/// `%LOCALAPPDATA%\VICUT\bin\ffmpeg.exe`, where discovery finds it.
/// Blocking — call only from a background executor.
#[cfg(windows)]
fn download_ffmpeg_windows() -> Result<(), String> {
    use std::process::Stdio;
    let script = "$ErrorActionPreference='Stop'; \
        $dst=Join-Path $env:LOCALAPPDATA 'VICUT\\bin'; \
        New-Item -ItemType Directory -Force -Path $dst | Out-Null; \
        $zip=Join-Path $env:TEMP 'vicut-ffmpeg.zip'; \
        Invoke-WebRequest -Uri 'https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip' -OutFile $zip; \
        $tmp=Join-Path $env:TEMP 'vicut-ffmpeg-extract'; \
        if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }; \
        Expand-Archive -Force -Path $zip -DestinationPath $tmp; \
        $ff=(Get-ChildItem -Recurse -Filter ffmpeg.exe $tmp | Select-Object -First 1).FullName; \
        if (-not $ff) { throw 'ffmpeg.exe not found in downloaded archive' }; \
        Copy-Item -Force $ff (Join-Path $dst 'ffmpeg.exe'); \
        Write-Output 'ok'";
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("could not start PowerShell: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        Err(last.trim().to_string())
    }
}

impl EditorState {
    /// Fresh demo document (same shape as the old shell stub, now editable).
    #[must_use]
    pub fn with_demo(cx: &mut Context<Self>) -> Self {
        let settings = AppSettings::load();
        let (width, height) = settings.default_dimensions();
        let (fps_num, fps_den) = settings.default_frame_rate();
        let project = Project::new(
            "demo-project",
            "Untitled project",
            width,
            height,
            FrameRate::new(fps_num, fps_den),
            "main-track",
        )
        .expect("demo project constants are valid");
        // Crash recovery (Phase 3): a leftover recovery journal from an
        // unsaved session is restored as the working document.
        let recovery_path = AppSettings::settings_path()
            .parent()
            .map(|parent| parent.join("recovery.json"))
            .unwrap_or_else(|| PathBuf::from("recovery.json"));
        let mut recovered = false;
        let mut extras = DocExtras::default();
        let mut assets: Vec<DesktopAsset> = Vec::new();
        let mut project = project;
        if let Ok(text) = std::fs::read_to_string(&recovery_path)
            && let Ok(loaded) = project_file::load_json(&text)
        {
            project = loaded.project;
            extras = loaded.extras;
            assets = loaded.assets;
            recovered = true;
        }
        let saved_snapshot = if recovered {
            None
        } else {
            Some((project.clone(), DocExtras::default()))
        };
        let project_name_input = Self::make_text_input(cx, "Project name");
        let marker_label_input = Self::make_text_input(cx, "Marker label");
        let text_clip_input = Self::make_text_input(cx, "Text…");
        let palette_input = Self::make_text_input(cx, "Search commands…");
        let scrub_input = Self::make_text_input(cx, "0");
        Self {
            project,
            extras,
            assets,
            timeline: TimelineState::default(),
            playing: false,
            file_path: None,
            dirty: recovered,
            status: if recovered {
                "Recovered unsaved work from a previous crash — Save to keep it.".to_string()
            } else {
                "Ready — open a .vicut project or import media.".to_string()
            },
            rev: 0,
            preview_image: None,
            preview_canvas_size: (0, 0),
            prev_frames_to_drop: Vec::new(),
            video_stream: None,
            video_stream_key: None,
            last_playback_at: None,
            preview_decode_pending: false,
            preview_source: None,
            preview_cache: Arc::new(Mutex::new(BoundedFrameCache::new(
                settings.frame_cache_bytes(),
            ))),
            decode_engine_active: "—".to_string(),
            proxy_manager: None,
            gpu_compositor: Arc::new(std::sync::OnceLock::new()),
            gpu_engine_active: "—".to_string(),
            scopes: None,
            scopes_image_cache: None,
            text_input_focused: false,
            show_palette: false,
            palette_input_focused: false,
            context_menu: None,
            editing_marker: None,
            monitor_rect: (0.0, 0.0, 0.0, 0.0),
            project_name_input,
            marker_label_input,
            text_clip_input,
            palette_input,
            scrub_input,
            text_target: TextSubmitTarget::Palette,
            drag_base: None,
            active_drag: None,
            export_state: None,
            show_export_modal: false,
            export_preset: vicut_media::ExportPreset::MatchProject,
            export_output_path: None,
            export_outcome: None,
            audio_engine: DesktopAudioEngine::new(),
            audio_cache: Arc::new(Mutex::new(AudioCache::new(AUDIO_CACHE_BYTES))),
            audio_gen: 0,
            audio_chunk_start: i64::MIN,
            audio_chunk_end: i64::MIN,
            audio_start_pending: false,
            audio_prefetch_pending: false,
            engine_download_pending: false,
            ffmpeg_banner_dismissed: false,
            settings,
            show_settings: false,
            settings_tab: 0,
            ffmpeg_status: "checking…".to_string(),
            left_tab: 0,
            inspector_tab: 0,
            loop_playback: false,
            last_autosave: Instant::now(),
            preview_error: None,
            saved_snapshot,
            past: Vec::new(),
            future: Vec::new(),
            id_counter: 1,
        }
    }

    // -- ids ---------------------------------------------------------------

    fn taken_ids(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        ids.insert(self.project.id.clone());
        ids.insert(self.project.tracks.main.id.clone());
        for track in [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
        {
            ids.insert(track.id.clone());
            for clip in &track.clips {
                ids.insert(clip.id.clone());
                if let Some(compound) = &clip.compound {
                    for child in &compound.clips {
                        ids.insert(child.id.clone());
                    }
                }
            }
        }
        for cue in &self.project.captions {
            ids.insert(cue.id.clone());
        }
        for marker in &self.project.markers {
            ids.insert(marker.id.clone());
        }
        for transition in &self.project.transitions {
            ids.insert(transition.id.clone());
        }
        for asset in &self.assets {
            ids.insert(asset.id.clone());
        }
        ids
    }

    fn next_id(&mut self, prefix: &str) -> String {
        let taken = self.taken_ids();
        loop {
            let candidate = format!("{prefix}_{}", self.id_counter);
            self.id_counter += 1;
            if !taken.contains(&candidate) {
                return candidate;
            }
        }
    }

    // -- history ------------------------------------------------------------

    fn bump_rev(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    /// Recompute `dirty` against the last saved/opened snapshot. Used by
    /// undo/redo so walking back to the saved state clears the unsaved dot.
    fn refresh_dirty(&mut self) {
        self.dirty = match &self.saved_snapshot {
            Some((project, extras)) => !(self.project == *project && self.extras == *extras),
            None => true,
        };
    }

    /// Journal the current state before an edit and clear the redo stack.
    /// Returns the cleared redo stack so a failed edit can restore it via
    /// [`Self::rollback`] — a failed edit must never wipe redo history.
    fn checkpoint(&mut self) -> Vec<(Project, DocExtras)> {
        // Any journaled edit while playing stops the live mix (the timeline
        // it was rendered from no longer exists).
        if self.playing {
            self.stop_audio_playback();
        }
        let saved_future = std::mem::take(&mut self.future);
        self.past.push((self.project.clone(), self.extras.clone()));
        if self.past.len() > HISTORY_CAP {
            self.past.remove(0);
        }
        self.bump_rev();
        saved_future
    }

    /// Undo a [`Self::checkpoint`] whose edit failed: pop the journal entry
    /// AND restore the redo stack the checkpoint cleared.
    fn rollback(&mut self, saved_future: Vec<(Project, DocExtras)>) {
        self.past.pop();
        self.future = saved_future;
        self.bump_rev();
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Undo one journal entry. Returns false when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some((project, extras)) = self.past.pop() else {
            return false;
        };
        self.future
            .push((self.project.clone(), self.extras.clone()));
        self.project = project;
        self.extras = extras;
        self.timeline.clear_selection();
        self.refresh_dirty();
        self.bump_rev();
        self.stop_audio_playback();
        self.status = "Undone.".to_string();
        true
    }

    /// Redo one journal entry. Returns false when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some((project, extras)) = self.future.pop() else {
            return false;
        };
        self.past.push((self.project.clone(), self.extras.clone()));
        self.project = project;
        self.extras = extras;
        self.timeline.clear_selection();
        self.refresh_dirty();
        self.bump_rev();
        self.stop_audio_playback();
        self.status = "Redone.".to_string();
        true
    }

    // -- project open/save ---------------------------------------------------

    /// Replace the session with a parsed project file.
    pub fn open_json(&mut self, text: &str, path: Option<PathBuf>) -> Result<(), ProjectFileError> {
        let LoadedProject {
            project,
            extras,
            assets,
        } = project_file::load_json(text)?;
        self.project = project;
        self.extras = extras;
        // Restore the persisted media bin (empty for web-written files).
        // `missing` was computed against disk at load; the open dialog
        // triggers background probe/thumbnail/waveform hydration for the
        // assets that are present.
        self.assets = assets;
        self.saved_snapshot = Some((self.project.clone(), self.extras.clone()));
        if let Some(old) = self.preview_image.take() {
            self.prev_frames_to_drop.push(old.2);
        }
        self.preview_decode_pending = false;
        self.stop_audio_playback();
        self.bump_rev();
        self.timeline = TimelineState::default();
        self.playing = false;
        self.past.clear();
        self.future.clear();
        self.file_path = path;
        self.dirty = false;
        self.clear_recovery_journal();
        self.status = format!("Opened {}.", self.project.name);
        Ok(())
    }

    pub fn load_file(&mut self, path: &Path) -> Result<(), String> {
        let text = crate::dialogs::read_text_file(path)?;
        self.open_json(&text, Some(path.to_path_buf()))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        let records: Vec<media::AssetRecord> = self.assets.iter().map(|a| a.record()).collect();
        project_file::save_json_with_assets(&self.project, &self.extras, &records)
    }

    pub fn save_file(&mut self, path: &Path) -> Result<(), String> {
        // Refuse to persist an invalid project; saving it would make the
        // on-disk file unloadable. The destination is untouched on error.
        if let Err(err) = self.project.validate() {
            return Err(format!(
                "cannot save invalid project {}: {}",
                path.display(),
                Self::validation_message(err)
            ));
        }
        let text = self.to_json();
        // Atomic save: write a temp file in the same directory, then
        // rename over the destination. A crash/disk-full mid-write can
        // never truncate the previous good file.
        let file_name = path
            .file_name()
            .ok_or_else(|| format!("cannot write {}: missing file name", path.display()))?;
        let tmp_path = path.with_file_name(format!(".{}.tmp", file_name.to_string_lossy()));
        std::fs::write(&tmp_path, &text)
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        if let Err(e) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("cannot write {}: {e}", path.display()));
        }
        self.file_path = Some(path.to_path_buf());
        self.saved_snapshot = Some((self.project.clone(), self.extras.clone()));
        self.dirty = false;
        self.clear_recovery_journal();
        self.status = format!("Saved {}.", path.display());
        Ok(())
    }

    // -- media bin ------------------------------------------------------------

    /// Import files into the session bin. Returns (imported, refused).
    pub fn import_paths(&mut self, paths: &[PathBuf]) -> (Vec<DesktopAsset>, Vec<ImportFailure>) {
        let taken = self.taken_ids();
        let (assets, failures) = media::import_files(paths, &taken);
        let count = assets.len();
        self.assets.extend(assets.clone());
        if count > 0 {
            self.bump_rev();
            self.status = format!("Imported {count} file(s).");
        }
        if !failures.is_empty() {
            self.status = format!("{} file(s) refused — see Browser panel.", failures.len());
        }
        for asset in &assets {
            if asset.has_video {
                self.maybe_enqueue_proxy(&asset.path);
            }
        }
        (assets, failures)
    }

    pub fn remove_asset(&mut self, asset_id: &str) -> bool {
        let removed_path = self
            .assets
            .iter()
            .find(|a| a.id == asset_id)
            .map(|a| a.path.clone());
        let before = self.assets.len();
        self.assets.retain(|a| a.id != asset_id);
        let removed = self.assets.len() != before;
        if removed {
            if let Some(path) = &removed_path {
                if let Ok(mut cache) = self.audio_cache.lock() {
                    cache.invalidate_path(path);
                }
            }
            if self.playing {
                self.stop_audio_playback();
            }
            self.bump_rev();
            self.status = format!("Removed asset {asset_id} (clips keep a Missing link).");
        }
        removed
    }

    /// Point a (missing) asset at a new file on disk. Clips reference assets
    /// by id, so every clip using this asset reconnects immediately:
    /// `missing` clears, stale decode-cache entries under the old path are
    /// invalidated, and `rev` bumps so the preview composite re-keys. The
    /// relink dialog re-runs probe/thumbnail/waveform hydration afterwards.
    pub fn relink_asset(&mut self, asset_id: &str, new_path: PathBuf) -> Result<(), String> {
        let (kind, mime) = media::infer_kind(&new_path)?;
        let metadata = std::fs::metadata(&new_path)
            .map_err(|e| format!("cannot read {}: {e}", new_path.display()))?;
        if !metadata.is_file() {
            return Err(format!("{} is not a file", new_path.display()));
        }
        let name = new_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("media")
            .to_string();
        let Some(asset) = self.assets.iter_mut().find(|a| a.id == asset_id) else {
            return Err(format!("asset {asset_id} not found"));
        };
        let old_path = std::mem::replace(&mut asset.path, new_path.clone());
        asset.name = name.clone();
        asset.kind = kind;
        asset.mime_type = mime.to_string();
        asset.size_bytes = metadata.len();
        asset.missing = false;
        // Probe-derived state belonged to the old file; hydration re-fills it.
        asset.duration_ticks = 0;
        asset.width = None;
        asset.height = None;
        asset.fps_num = None;
        asset.fps_den = None;
        asset.has_video = false;
        asset.has_audio = false;
        asset.thumbnail = None;
        asset.waveform = None;
        if let Ok(mut cache) = self.preview_cache.lock() {
            cache.invalidate_path(&old_path);
        }
        if let Ok(mut cache) = self.audio_cache.lock() {
            cache.invalidate_path(&old_path);
        }
        if self.playing {
            self.stop_audio_playback();
        }
        self.dirty = true;
        self.bump_rev();
        self.status = format!("Relinked {name} → {}.", new_path.display());
        Ok(())
    }

    /// Append a new overlay (video) lane. Journaled (undoable).
    pub fn add_overlay_track(&mut self) -> Result<String, String> {
        self.add_track_of_kind(vicut_core::TrackKind::Overlay, "Video")
    }

    /// Append a new audio lane. Journaled (undoable).
    pub fn add_audio_track(&mut self) -> Result<String, String> {
        self.add_track_of_kind(vicut_core::TrackKind::Audio, "Audio")
    }

    fn add_track_of_kind(
        &mut self,
        kind: vicut_core::TrackKind,
        label: &str,
    ) -> Result<String, String> {
        let id = self.next_id("track");
        let count = match kind {
            vicut_core::TrackKind::Overlay => self.project.tracks.overlay.len(),
            vicut_core::TrackKind::Audio => self.project.tracks.audio.len(),
            vicut_core::TrackKind::Main => 0,
        };
        let name = format!("{label} {}", count + 1);
        let saved_future = self.checkpoint();
        match self.project.add_track(id.clone(), kind, name) {
            Ok(()) => {
                self.dirty = true;
                self.status = format!("Added {label} track {id}.");
                Ok(id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Remove a lane and its clips. The main track is structural and refuses;
    /// core also refuses locked lanes and drops the lane's transitions.
    /// Selection entries pointing at removed clips are pruned, and the
    /// track's sidecar extras go with it. Journaled (undoable).
    pub fn remove_track(&mut self, track_id: &str) -> Result<(), String> {
        if track_id == self.project.tracks.main.id {
            return Err("the main track cannot be removed".to_string());
        }
        let removed_clip_ids: Vec<String> = self
            .project
            .tracks
            .find_track(track_id)
            .map(|track| track.clips.iter().map(|c| c.id.clone()).collect())
            .unwrap_or_default();
        let saved_future = self.checkpoint();
        match self.project.remove_track(track_id) {
            Ok(()) => {
                self.extras.drop_track(track_id);
                self.timeline
                    .selection
                    .retain(|id| !removed_clip_ids.contains(id));
                self.dirty = true;
                self.status = format!("Removed track {track_id}.");
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Fold a background-probe result into the session asset table
    /// (real duration/dimensions replace the import-time placeholders).
    pub fn apply_probe_result(&mut self, asset_id: &str, info: &MediaInfo) -> bool {
        let Some(asset) = self.assets.iter_mut().find(|a| a.id == asset_id) else {
            return false;
        };
        asset.apply_probe(info);
        // Clips placed before the probe landed used the 5s placeholder
        // duration (the duration_ticks == 0 sentinel); stretch them to the
        // probed length so long videos are never silently truncated.
        if info.duration_ticks > 0 {
            let track_ids: Vec<String> = std::iter::once(self.project.tracks.main.id.clone())
                .chain(self.project.tracks.overlay.iter().map(|t| t.id.clone()))
                .chain(self.project.tracks.audio.iter().map(|t| t.id.clone()))
                .collect();
            for track_id in track_ids {
                let Some(track) = self.project.tracks.find_track_mut(&track_id) else {
                    continue;
                };
                let clones: Vec<vicut_core::Clip> = track
                    .clips
                    .iter()
                    .filter(|clip| {
                        clip.asset_id.as_deref() == Some(asset_id)
                            && clip.duration.as_ticks() == crate::media::STILL_HOLD_TICKS
                    })
                    .map(|clip| {
                        let mut next = clip.clone();
                        next.duration = MediaTime::from_ticks(
                            (info.duration_ticks as f64 / f64::from(clip.speed.max(0.05))).round()
                                as i64,
                        );
                        next
                    })
                    .collect();
                for next in clones {
                    let _ = track.update_clip(next);
                }
            }
            self.refresh_dirty();
        }
        self.bump_rev();
        true
    }

    /// Resolve FFmpeg binaries honoring the Settings > Engine override
    /// (empty = auto-detect: env → exe sibling → tools/ffmpeg → PATH).
    pub fn media_binaries(&self) -> Result<MediaBinaries, String> {
        let override_path = if self.settings.ffmpeg_path.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(&self.settings.ffmpeg_path))
        };
        MediaBinaries::discover_with_override(override_path.as_deref()).map_err(|e| e.to_string())
    }

    /// Font file for `drawtext` export: the Settings > Engine override when
    /// configured, otherwise the media engine's system-font search. Empty
    /// when nothing was found (export then fails loudly if text exists).
    pub fn resolved_text_font(&self) -> PathBuf {
        let configured = self.settings.text_font_path.trim();
        if !configured.is_empty() {
            return PathBuf::from(configured);
        }
        vicut_media::default_font_path().unwrap_or_default()
    }

    /// Probe `ffmpeg -version` in the background and publish the result to
    /// `ffmpeg_status` (Engine tab + missing-engine banner). Never blocks
    /// the UI.
    pub fn check_ffmpeg(&mut self, cx: &mut Context<Self>) {
        let override_path = if self.settings.ffmpeg_path.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(&self.settings.ffmpeg_path))
        };
        let bg = cx.background_executor().spawn(async move {
            MediaBinaries::discover_with_override(override_path.as_deref())
                .and_then(|bins| vicut_media::ffmpeg_version(&bins))
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = bg.await;
            weak.update(cx, |e, _cx| {
                match result {
                    Ok(version) => e.ffmpeg_status = format!("FFmpeg {version}"),
                    Err(message) => {
                        // Re-show the banner whenever detection fails anew.
                        e.ffmpeg_banner_dismissed = false;
                        e.ffmpeg_status =
                            format!("FFmpeg not found: {message} — see Settings > Engine");
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Download a static `ffmpeg.exe` into `%LOCALAPPDATA%\VICUT\bin`
    /// (slim-build bootstrap; discovery checks that cache right after the
    /// exe sidecar). Runs off the UI thread; the outcome lands on the
    /// status line, and success re-runs FFmpeg detection.
    pub fn download_ffmpeg(&mut self, cx: &mut Context<Self>) {
        if self.engine_download_pending {
            self.status = "FFmpeg engine download already in progress…".to_string();
            return;
        }
        #[cfg(not(windows))]
        {
            self.status =
                "FFmpeg engine download is Windows-only; install ffmpeg and set VICUT_FFMPEG."
                    .to_string();
            #[allow(unreachable_code)]
            return;
        }
        #[cfg(windows)]
        {
            self.engine_download_pending = true;
            self.status = "Downloading FFmpeg media engine (one-time)…".to_string();
            let bg = cx
                .background_executor()
                .spawn(async move { download_ffmpeg_windows() });
            cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
                let result = bg.await;
                weak.update(cx, |e, cx| {
                    e.engine_download_pending = false;
                    match result {
                        Ok(()) => {
                            e.status = "FFmpeg engine downloaded.".to_string();
                            e.preview_source = None;
                            e.check_ffmpeg(cx);
                        }
                        Err(message) => {
                            e.status = format!(
                                "FFmpeg download failed: {message} — set a path in Settings > Engine."
                            );
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Persist settings, apply the theme, rebuild caches to the new caps,
    /// and re-check FFmpeg. Called by every Settings modal control.
    pub fn apply_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings.save() {
            self.status = "Settings could not be saved to disk.".to_string();
        }
        self.settings.apply_theme();
        self.preview_cache = Arc::new(Mutex::new(BoundedFrameCache::new(
            self.settings.frame_cache_bytes(),
        )));
        self.audio_cache = Arc::new(Mutex::new(AudioCache::new(
            self.settings.audio_cache_bytes(),
        )));
        // The decode source may hold a stale binary path after an override
        // change; recreate it lazily on the next preview request.
        self.preview_source = None;
        // Phase 3: locale switch rebuilds native menus; shortcut preset
        // rebinds its keys (later bindings win; stale preset keys are
        // shadowed with NoAction inside `apply_shortcut_preset`).
        cx.set_menus(crate::build_menus(&self.settings.locale));
        crate::apply_shortcut_preset(cx, &self.settings.shortcut_preset);
        self.bump_rev();
        self.check_ffmpeg(cx);
    }

    /// Drop the cached decode source and playback stream so the next
    /// preview rebuilds them under the current Settings decode engine.
    pub fn reset_decode_engine(&mut self) {
        self.preview_source = None;
        self.video_stream = None;
        self.video_stream_key = None;
        self.decode_engine_active = "—".to_string();
    }

    /// Forget the initialized GPU compositor so the next preview
    /// re-initializes under the current Settings GPU acceleration toggle.
    pub fn reset_gpu_engine(&mut self) {
        self.gpu_compositor = Arc::new(std::sync::OnceLock::new());
        self.gpu_engine_active = "—".to_string();
    }

    /// Push the Settings proxy disk cap into the live proxy manager.
    pub fn set_proxy_cap_bytes(&mut self) {
        if let Some(manager) = &self.proxy_manager {
            manager.set_cap_bytes(self.settings.proxy_cap_bytes());
        }
    }

    // -- Phase 3: text inputs, transactions, scrub/gizmo drags --------------

    /// Create one fixed TextInput whose submit/cancel handlers read the
    /// editor's current `text_target` at commit time (inputs are
    /// retargeted on focus, so handlers must stay dynamic).
    fn make_text_input(
        cx: &mut Context<Self>,
        placeholder: &'static str,
    ) -> gpui::Entity<TextInput> {
        let input = cx.new(|cx| TextInput::new(cx, placeholder));
        let submit = Rc::new(move |text: &str, app: &mut gpui::App| {
            let text = text.to_string();
            let editor = app.global::<crate::ActiveEditor>().0.clone();
            editor.update(app, |e, cx| {
                let target = e.text_target.clone();
                e.submit_text_input(&target, &text);
                cx.notify();
            });
        });
        let cancel = Rc::new(move |app: &mut gpui::App| {
            let editor = app.global::<crate::ActiveEditor>().0.clone();
            editor.update(app, |e, cx| {
                let was_palette = matches!(e.text_target, TextSubmitTarget::Palette);
                e.text_input_focused = false;
                e.palette_input_focused = false;
                if was_palette {
                    e.show_palette = false;
                }
                cx.notify();
            });
        });
        input.update(cx, |input, _cx| input.set_handlers(submit, cancel));
        input
    }

    /// Focus one fixed text input for `target`, synced to its current
    /// value. Callers own a `Window` (panel mouse handlers, shell).
    pub fn focus_text_input(
        &mut self,
        target: &TextSubmitTarget,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.text_target = target.clone();
        let (input, content): (gpui::Entity<TextInput>, String) = match target {
            TextSubmitTarget::ProjectName => {
                (self.project_name_input.clone(), self.project.name.clone())
            }
            TextSubmitTarget::MarkerLabel(id) => (
                self.marker_label_input.clone(),
                self.project
                    .markers
                    .iter()
                    .find(|m| &m.id == id)
                    .map(|m| m.name.clone())
                    .unwrap_or_default(),
            ),
            TextSubmitTarget::TextClip { track, clip } => (
                self.text_clip_input.clone(),
                self.clip_ref(track, clip)
                    .and_then(|c| c.text.as_ref())
                    .map(|t| t.text.clone())
                    .unwrap_or_default(),
            ),
            TextSubmitTarget::Palette => (self.palette_input.clone(), String::new()),
            TextSubmitTarget::Scrub(scrub) => (
                self.scrub_input.clone(),
                self.scrub_value(scrub)
                    .map(|v| format!("{v:.4}"))
                    .unwrap_or_default(),
            ),
        };
        input.update(cx, |input, cx| input.set_content(&content, cx));
        window.focus(&input.focus_handle(cx));
        self.text_input_focused = true;
        if matches!(target, TextSubmitTarget::Palette) {
            self.palette_input_focused = true;
        }
        cx.notify();
    }

    /// Focus the command-palette search input (shell pending-focus path).
    pub fn focus_palette_input(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.focus_text_input(&TextSubmitTarget::Palette, window, cx);
    }

    /// Palette search text (live, read from the input entity by the shell).
    pub fn palette_query(&self, cx: &gpui::App) -> String {
        self.palette_input.read(cx).content_str().to_string()
    }

    pub fn project_name_input(&self) -> gpui::Entity<TextInput> {
        self.project_name_input.clone()
    }

    pub fn scrub_input(&self) -> gpui::Entity<TextInput> {
        self.scrub_input.clone()
    }

    pub fn text_target(&self) -> &TextSubmitTarget {
        &self.text_target
    }

    pub fn marker_label_input(&self) -> gpui::Entity<TextInput> {
        self.marker_label_input.clone()
    }

    pub fn text_clip_input(&self) -> gpui::Entity<TextInput> {
        self.text_clip_input.clone()
    }

    pub fn palette_input(&self) -> gpui::Entity<TextInput> {
        self.palette_input.clone()
    }

    /// Apply a TextInput commit for the current target (Enter key or a
    /// panel-side submit). Every failure surfaces in the status line.
    pub fn submit_text_input(&mut self, target: &TextSubmitTarget, text: &str) {
        self.text_input_focused = false;
        match target {
            TextSubmitTarget::ProjectName => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    self.status = "Project name cannot be empty.".to_string();
                    return;
                }
                let saved_future = self.checkpoint();
                let old_name = std::mem::replace(&mut self.project.name, name);
                match self.project.validate() {
                    Ok(()) => {
                        self.dirty = true;
                        self.status = "Project renamed.".to_string();
                    }
                    Err(err) => {
                        self.project.name = old_name;
                        self.rollback(saved_future);
                        self.status = Self::validation_message(err);
                    }
                }
            }
            TextSubmitTarget::MarkerLabel(id) => {
                let saved_future = self.checkpoint();
                match self.project.rename_marker(id, text) {
                    Ok(()) => {
                        self.dirty = true;
                        self.status = "Marker renamed.".to_string();
                    }
                    Err(err) => {
                        self.rollback(saved_future);
                        self.status = Self::validation_message(err);
                    }
                }
                if self.editing_marker.as_deref() == Some(id.as_str()) {
                    self.editing_marker = None;
                }
            }
            TextSubmitTarget::TextClip { track, clip } => {
                let track = track.clone();
                let clip = clip.clone();
                let text = text.to_string();
                if let Err(message) =
                    self.mutate_clip(&track, &clip, "Text updated.".to_string(), move |c| {
                        match &mut c.text {
                            Some(style) => {
                                let changed = style.text != text;
                                style.text = text.clone();
                                changed
                            }
                            None => false,
                        }
                    })
                {
                    self.status = message;
                }
            }
            TextSubmitTarget::Palette => {
                self.show_palette = false;
                self.palette_input_focused = false;
            }
            TextSubmitTarget::Scrub(scrub) => match text.trim().parse::<f64>() {
                Ok(value) => {
                    if let Err(message) = self.apply_scrub_final(scrub, value) {
                        self.status = message;
                    }
                }
                Err(_) => {
                    self.status = format!("\"{text}\" is not a number.");
                }
            },
        }
        self.bump_rev();
    }

    /// Localized chrome string for the active settings locale.
    #[must_use]
    pub fn t(&self, key: vicut_text::StrKey) -> &'static str {
        vicut_text::translate(key, self.settings.locale())
    }

    fn clip_ref<'a>(&'a self, track_id: &str, clip_id: &str) -> Option<&'a vicut_core::Clip> {
        self.project
            .tracks
            .find_track(track_id)?
            .clips
            .iter()
            .find(|c| c.id == clip_id)
    }

    fn selected_clip_refs(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for track in [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
        {
            for clip in &track.clips {
                if self.timeline.selection.iter().any(|s| s == &clip.id) {
                    out.push((track.id.clone(), clip.id.clone()));
                }
            }
        }
        out
    }

    // -- drag transactions (scrub / gizmo live preview, one undo) -----------

    fn begin_drag_transaction(&mut self) {
        if self.playing {
            self.stop_audio_playback();
        }
        self.drag_base = Some((self.project.clone(), self.extras.clone()));
    }

    fn commit_drag_transaction(&mut self, status: &str) {
        if let Some(base) = self.drag_base.take() {
            self.past.push(base);
            if self.past.len() > HISTORY_CAP {
                self.past.remove(0);
            }
            self.future.clear();
            self.refresh_dirty();
            self.status = status.to_string();
        }
        self.bump_rev();
    }

    fn abort_drag_transaction(&mut self) {
        if let Some((project, extras)) = self.drag_base.take() {
            self.project = project;
            self.extras = extras;
        }
        self.bump_rev();
    }

    /// Global mouse-move forwarding (shell registers the listener);
    /// routes to the active scrub/gizmo/pane drag. `shift` is the
    /// Shift modifier (free scale / 15° rotation snap).
    pub fn drag_mouse_move(&mut self, x: f32, y: f32, shift: bool) {
        enum Job {
            Scrub {
                target: ScrubTarget,
                value: f64,
            },
            Gizmo {
                track: String,
                clip: String,
                mode: GizmoMode,
            },
            Pane {
                kind: PaneKind,
                value: f32,
            },
        }
        let job = match &self.active_drag {
            None => return,
            Some(ActiveDrag::Scrub {
                target,
                start_x,
                start_value,
            }) => Job::Scrub {
                target: target.clone(),
                value: start_value + f64::from(x - *start_x) * Self::scrub_step(target),
            },
            Some(ActiveDrag::Pane {
                kind,
                start_x,
                start_y,
                start_value,
            }) => Job::Pane {
                kind: *kind,
                value: start_value
                    + if *kind == PaneKind::Timeline {
                        y - *start_y
                    } else {
                        x - *start_x
                    },
            },
            Some(ActiveDrag::Gizmo {
                track, clip, mode, ..
            }) => Job::Gizmo {
                track: track.clone(),
                clip: clip.clone(),
                mode: *mode,
            },
        };
        match job {
            Job::Scrub { target, value } => self.scrub_apply_live(&target, value),
            Job::Pane { kind, value } => {
                match kind {
                    PaneKind::Browser => {
                        self.settings.browser_w = AppSettings::clamp_browser_w(value);
                    }
                    PaneKind::Inspector => {
                        self.settings.inspector_w = AppSettings::clamp_inspector_w(value);
                    }
                    PaneKind::Timeline => {
                        self.settings.timeline_h = AppSettings::clamp_timeline_h(value);
                    }
                }
                self.bump_rev();
            }
            Job::Gizmo { track, clip, mode } => {
                self.gizmo_apply_live(&track, &clip, mode, x, y, shift);
            }
        }
    }

    /// Global mouse-up forwarding: commit the drag as one undo step
    /// (scrub/gizmo) or persist pane sizes (settings, unjournaled).
    pub fn drag_mouse_up(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.active_drag.take() else {
            return;
        };
        match drag {
            ActiveDrag::Scrub {
                target,
                start_x: _,
                start_value,
            } => {
                let now = self.scrub_value(&target).unwrap_or(start_value);
                if (now - start_value).abs() > 1e-9 {
                    self.commit_drag_transaction("Value updated.");
                } else {
                    self.abort_drag_transaction();
                }
            }
            ActiveDrag::Gizmo { .. } => {
                let changed = self
                    .drag_base
                    .as_ref()
                    .is_some_and(|(project, _)| *project != self.project);
                if changed {
                    self.commit_drag_transaction("Transform updated.");
                } else {
                    self.abort_drag_transaction();
                }
            }
            ActiveDrag::Pane { .. } => {
                self.drag_base.take();
                if !self.settings.save() {
                    self.status = "Layout could not be saved.".to_string();
                }
            }
        }
        cx.notify();
    }

    pub fn begin_pane_resize(&mut self, kind: PaneKind, x: f32, y: f32) {
        let start_value = match kind {
            PaneKind::Browser => self.settings.browser_w,
            PaneKind::Inspector => self.settings.inspector_w,
            PaneKind::Timeline => self.settings.timeline_h,
        };
        self.active_drag = Some(ActiveDrag::Pane {
            kind,
            start_x: x,
            start_y: y,
            start_value,
        });
    }

    #[must_use]
    pub fn is_gizmo_move_dragging(&self) -> bool {
        matches!(
            self.active_drag,
            Some(ActiveDrag::Gizmo {
                mode: GizmoMode::Move,
                ..
            })
        )
    }

    // -- scrub numbers --------------------------------------------------------

    fn set_grade_field_value(grade: &mut vicut_core::ColorGrade, key: &str, value: f32) {
        match key {
            "exposure" => grade.exposure = value,
            "brightness" => grade.brightness = value,
            "contrast" => grade.contrast = value,
            "saturation" => grade.saturation = value,
            "highlights" => grade.highlights = value,
            "shadows" => grade.shadows = value,
            "whites" => grade.whites = value,
            "blacks" => grade.blacks = value,
            "vibrance" => grade.vibrance = value,
            "tint" => grade.tint = value,
            _ => grade.temperature = value,
        }
    }

    fn scrub_set_on_clip(clip: &mut vicut_core::Clip, target: &ScrubTarget, value: f64) -> bool {
        match target {
            ScrubTarget::Transform { field, .. } => {
                let v = value as f32;
                let tr = &mut clip.transform;
                match field {
                    TransformField::X => {
                        let changed = tr.x != Some(v);
                        tr.x = Some(v);
                        changed
                    }
                    TransformField::Y => {
                        let changed = tr.y != Some(v);
                        tr.y = Some(v);
                        changed
                    }
                    TransformField::Scale => {
                        let changed = tr.scale != Some(v);
                        tr.scale = Some(v);
                        tr.scale_x = None;
                        tr.scale_y = None;
                        changed
                    }
                    TransformField::Rotation => {
                        let changed = tr.rotation != Some(v);
                        tr.rotation = Some(v);
                        changed
                    }
                    TransformField::Opacity => {
                        let changed = tr.opacity != Some(v);
                        tr.opacity = Some(v);
                        changed
                    }
                }
            }
            ScrubTarget::Grade { field, .. } => {
                let mut grade = vicut_core::ColorGrade::from_effects(&clip.effects);
                Self::set_grade_field_value(&mut grade, field, value as f32);
                let grade = grade.clamped();
                if vicut_core::ColorGrade::from_effects(&clip.effects) == grade {
                    return false;
                }
                clip.effects.retain(|effect| {
                    !matches!(
                        effect.effect_type,
                        vicut_core::EffectType::Exposure
                            | vicut_core::EffectType::Brightness
                            | vicut_core::EffectType::Contrast
                            | vicut_core::EffectType::Saturate
                            | vicut_core::EffectType::Temperature
                            | vicut_core::EffectType::Highlights
                            | vicut_core::EffectType::Shadows
                            | vicut_core::EffectType::Whites
                            | vicut_core::EffectType::Blacks
                            | vicut_core::EffectType::Vibrance
                    ) && !(effect.effect_type == vicut_core::EffectType::Tint
                        && effect.params.is_none())
                });
                clip.effects.extend(grade.to_effects(&clip.id));
                true
            }
            ScrubTarget::Volume { .. } => {
                let v = (value as f32).clamp(0.0, 2.0);
                let changed = (clip.volume - v).abs() > f32::EPSILON;
                clip.volume = v;
                changed
            }
            ScrubTarget::Speed { .. } => {
                let v = (value as f32).clamp(0.05, 100.0);
                let changed = (clip.speed - v).abs() > f32::EPSILON;
                clip.speed = v;
                changed
            }
            ScrubTarget::TransitionDuration { .. } => false,
        }
    }

    fn scrub_value(&self, target: &ScrubTarget) -> Option<f64> {
        match target {
            ScrubTarget::Transform { track, clip, field } => {
                let clip = self.clip_ref(track, clip)?;
                let tr = &clip.transform;
                Some(match field {
                    TransformField::X => f64::from(tr.x.unwrap_or(0.0)),
                    TransformField::Y => f64::from(tr.y.unwrap_or(0.0)),
                    TransformField::Scale => {
                        f64::from(tr.scale.unwrap_or(1.0) * tr.scale_x.unwrap_or(1.0))
                    }
                    TransformField::Rotation => f64::from(tr.rotation.unwrap_or(0.0)),
                    TransformField::Opacity => f64::from(tr.opacity.unwrap_or(1.0)),
                })
            }
            ScrubTarget::Grade { track, clip, field } => {
                let clip = self.clip_ref(track, clip)?;
                let g = vicut_core::ColorGrade::from_effects(&clip.effects);
                Some(match *field {
                    "exposure" => f64::from(g.exposure),
                    "brightness" => f64::from(g.brightness),
                    "contrast" => f64::from(g.contrast),
                    "saturation" => f64::from(g.saturation),
                    "highlights" => f64::from(g.highlights),
                    "shadows" => f64::from(g.shadows),
                    "whites" => f64::from(g.whites),
                    "blacks" => f64::from(g.blacks),
                    "vibrance" => f64::from(g.vibrance),
                    "tint" => f64::from(g.tint),
                    _ => f64::from(g.temperature),
                })
            }
            ScrubTarget::Volume { track, clip } => {
                Some(f64::from(self.clip_ref(track, clip)?.volume))
            }
            ScrubTarget::Speed { track, clip } => {
                Some(f64::from(self.clip_ref(track, clip)?.speed))
            }
            ScrubTarget::TransitionDuration { track, at_ticks } => self
                .project
                .transitions
                .iter()
                .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks)
                .map(|t| t.duration.as_ticks() as f64 / 120_000.0),
        }
    }

    fn scrub_default(target: &ScrubTarget) -> f64 {
        match target {
            ScrubTarget::Transform { field, .. } => match field {
                TransformField::Scale | TransformField::Opacity => 1.0,
                _ => 0.0,
            },
            ScrubTarget::Grade { field, .. } => match *field {
                "brightness" | "contrast" | "saturation" => 1.0,
                _ => 0.0,
            },
            ScrubTarget::Volume { .. } | ScrubTarget::Speed { .. } => 1.0,
            ScrubTarget::TransitionDuration { .. } => 1.0,
        }
    }

    fn scrub_clamp(target: &ScrubTarget, value: f64) -> f64 {
        let (min, max) = match target {
            ScrubTarget::Transform { field, .. } => match field {
                TransformField::X | TransformField::Y => (-4096.0, 4096.0),
                TransformField::Scale => (0.05, 8.0),
                TransformField::Rotation => (-1080.0, 1080.0),
                TransformField::Opacity => (0.0, 1.0),
            },
            ScrubTarget::Grade { field, .. } => match *field {
                "exposure" => (-3.0, 3.0),
                "brightness" | "contrast" | "saturation" => (0.0, 2.0),
                _ => (-1.0, 1.0),
            },
            ScrubTarget::Volume { .. } => (0.0, 2.0),
            ScrubTarget::Speed { .. } => (0.05, 100.0),
            ScrubTarget::TransitionDuration { .. } => (0.05, 30.0),
        };
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            Self::scrub_default(target)
        }
    }

    fn scrub_step(target: &ScrubTarget) -> f64 {
        match target {
            ScrubTarget::Transform { field, .. } => match field {
                TransformField::X | TransformField::Y => 1.0,
                TransformField::Scale => 0.005,
                TransformField::Rotation => 0.5,
                TransformField::Opacity => 0.005,
            },
            ScrubTarget::Grade { field, .. } => {
                if *field == "exposure" {
                    0.01
                } else {
                    0.005
                }
            }
            ScrubTarget::Volume { .. } => 0.005,
            ScrubTarget::Speed { .. } => 0.01,
            ScrubTarget::TransitionDuration { .. } => 0.02,
        }
    }

    fn scrub_apply_live(&mut self, target: &ScrubTarget, value: f64) {
        let value = Self::scrub_clamp(target, value);
        let mut trial = self.project.clone();
        let changed = match target {
            ScrubTarget::TransitionDuration { track, at_ticks } => match trial
                .transitions
                .iter_mut()
                .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks)
            {
                Some(tr) => {
                    let duration = MediaTime::from_ticks((value * 120_000.0).round() as i64);
                    let changed = tr.duration != duration;
                    tr.duration = duration;
                    changed
                }
                None => false,
            },
            ScrubTarget::Transform { track, clip, .. }
            | ScrubTarget::Grade { track, clip, .. }
            | ScrubTarget::Volume { track, clip }
            | ScrubTarget::Speed { track, clip } => match trial
                .tracks
                .find_track_mut(track)
                .and_then(|t| t.clips.iter_mut().find(|c| &c.id == clip))
            {
                Some(c) => Self::scrub_set_on_clip(c, target, value),
                None => false,
            },
        };
        if !changed {
            return;
        }
        if let Err(err) = trial.validate() {
            self.status = Self::validation_message(err);
            return;
        }
        self.project = trial;
        self.bump_rev();
    }

    /// Journaled final apply (typing commit + right-click reset): one
    /// undo checkpoint via the normal mutate paths.
    pub fn apply_scrub_final(&mut self, target: &ScrubTarget, value: f64) -> Result<(), String> {
        let value = Self::scrub_clamp(target, value);
        match target {
            ScrubTarget::TransitionDuration { track, at_ticks } => {
                let saved_future = self.checkpoint();
                let found = self
                    .project
                    .transitions
                    .iter_mut()
                    .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks);
                let Some(tr) = found else {
                    self.rollback(saved_future);
                    return Err("transition not found".to_string());
                };
                let old_duration = tr.duration;
                tr.duration = MediaTime::from_ticks((value * 120_000.0).round() as i64);
                match self.project.validate() {
                    Ok(()) => {
                        self.dirty = true;
                        self.status = "Transition duration updated.".to_string();
                        self.bump_rev();
                        Ok(())
                    }
                    Err(err) => {
                        if let Some(tr) = self
                            .project
                            .transitions
                            .iter_mut()
                            .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks)
                        {
                            tr.duration = old_duration;
                        }
                        self.rollback(saved_future);
                        Err(Self::validation_message(err))
                    }
                }
            }
            ScrubTarget::Transform { track, clip, .. }
            | ScrubTarget::Grade { track, clip, .. }
            | ScrubTarget::Volume { track, clip }
            | ScrubTarget::Speed { track, clip } => {
                let track = track.clone();
                let clip = clip.clone();
                let target = target.clone();
                self.mutate_clip(&track, &clip, "Value updated.".to_string(), move |c| {
                    Self::scrub_set_on_clip(c, &target, value)
                })
            }
        }
    }

    pub fn begin_scrub(&mut self, target: ScrubTarget, start_x: f32) {
        let track_id = match &target {
            ScrubTarget::Transform { track, .. }
            | ScrubTarget::Grade { track, .. }
            | ScrubTarget::Volume { track, .. }
            | ScrubTarget::Speed { track, .. }
            | ScrubTarget::TransitionDuration { track, .. } => track.as_str(),
        };
        if let Some(track) = self.project.tracks.find_track(track_id)
            && track.locked
        {
            self.status = format!("track '{}' is locked", track.name);
            return;
        }
        let Some(start_value) = self.scrub_value(&target) else {
            self.status = "clip not found for scrub".to_string();
            return;
        };
        self.begin_drag_transaction();
        self.active_drag = Some(ActiveDrag::Scrub {
            target,
            start_x,
            start_value,
        });
    }

    pub fn scrub_reset_default(&mut self, target: &ScrubTarget) {
        let default = Self::scrub_default(target);
        if let Err(message) = self.apply_scrub_final(target, default) {
            self.status = message;
        }
    }

    pub fn open_scrub_typing(
        &mut self,
        target: ScrubTarget,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_text_input(&TextSubmitTarget::Scrub(target), window, cx);
    }

    // -- preview gizmo --------------------------------------------------------

    pub fn begin_gizmo(&mut self, mode: GizmoMode, track: String, clip: String, x: f32, y: f32) {
        if let Some(track_ref) = self.project.tracks.find_track(&track)
            && track_ref.locked
        {
            self.status = format!("track '{}' is locked", track_ref.name);
            return;
        }
        let Some(c) = self.clip_ref(&track, &clip) else {
            return;
        };
        let tr = &c.transform;
        let orig_uniform = tr.scale.unwrap_or(1.0);
        let orig_x = tr.x.unwrap_or(0.0);
        let orig_y = tr.y.unwrap_or(0.0);
        let orig_scale_x = orig_uniform * tr.scale_x.unwrap_or(1.0);
        let orig_scale_y = orig_uniform * tr.scale_y.unwrap_or(1.0);
        let orig_rotation = tr.rotation.unwrap_or(0.0);
        self.timeline.select(&clip);
        self.begin_drag_transaction();
        let center_x = self.monitor_rect.0 + self.monitor_rect.2 / 2.0;
        let center_y = self.monitor_rect.1 + self.monitor_rect.3 / 2.0;
        let start_angle = f64::from(y - center_y).atan2(f64::from(x - center_x));
        self.active_drag = Some(ActiveDrag::Gizmo {
            track,
            clip,
            mode,
            start_x: x,
            start_y: y,
            orig_x,
            orig_y,
            orig_scale_x,
            orig_scale_y,
            orig_uniform,
            orig_rotation,
            start_angle,
        });
    }

    fn gizmo_apply_live(
        &mut self,
        track: &str,
        clip: &str,
        mode: GizmoMode,
        x: f32,
        y: f32,
        shift: bool,
    ) {
        let Some(ActiveDrag::Gizmo {
            start_x,
            start_y,
            orig_x,
            orig_y,
            orig_scale_x,
            orig_scale_y,
            orig_uniform,
            orig_rotation,
            start_angle,
            ..
        }) = &self.active_drag
        else {
            return;
        };
        let (
            start_x,
            start_y,
            orig_x,
            orig_y,
            orig_scale_x,
            orig_scale_y,
            orig_uniform,
            orig_rotation,
            start_angle,
        ) = (
            *start_x,
            *start_y,
            *orig_x,
            *orig_y,
            *orig_scale_x,
            *orig_scale_y,
            *orig_uniform,
            *orig_rotation,
            *start_angle,
        );
        let canvas_w = self.project.width.max(1) as f32;
        let canvas_h = self.project.height.max(1) as f32;
        let scale_x_px = if self.monitor_rect.2 > 0.0 {
            self.monitor_rect.2 / canvas_w
        } else {
            1.0
        };
        let scale_y_px = if self.monitor_rect.3 > 0.0 {
            self.monitor_rect.3 / canvas_h
        } else {
            1.0
        };
        let mut trial = self.project.clone();
        let Some(c) = trial
            .tracks
            .find_track_mut(track)
            .and_then(|t| t.clips.iter_mut().find(|cc| cc.id == clip))
        else {
            return;
        };
        match mode {
            GizmoMode::Move => {
                c.transform.x = Some(orig_x + (x - start_x) / scale_x_px.max(0.01));
                c.transform.y = Some(orig_y + (y - start_y) / scale_y_px.max(0.01));
            }
            GizmoMode::Scale => {
                if shift {
                    let fx = (1.0 + (x - start_x) / self.monitor_rect.2.max(1.0)).clamp(0.05, 8.0);
                    let fy = (1.0 + (y - start_y) / self.monitor_rect.3.max(1.0)).clamp(0.05, 8.0);
                    c.transform.scale_x = Some((orig_scale_x * fx / orig_uniform).clamp(0.05, 8.0));
                    c.transform.scale_y = Some((orig_scale_y * fy / orig_uniform).clamp(0.05, 8.0));
                } else {
                    let f = (1.0 + ((x - start_x) + (y - start_y)) / self.monitor_rect.2.max(1.0))
                        .clamp(0.05, 8.0);
                    c.transform.scale_x = Some((orig_scale_x * f / orig_uniform).clamp(0.05, 8.0));
                    c.transform.scale_y = Some((orig_scale_y * f / orig_uniform).clamp(0.05, 8.0));
                }
            }
            GizmoMode::Rotate => {
                let center_x = self.monitor_rect.0 + self.monitor_rect.2 / 2.0;
                let center_y = self.monitor_rect.1 + self.monitor_rect.3 / 2.0;
                let angle = f64::from(y - center_y).atan2(f64::from(x - center_x));
                let mut rotation = f64::from(orig_rotation) + (angle - start_angle).to_degrees();
                if shift {
                    rotation = (rotation / 15.0).round() * 15.0;
                }
                c.transform.rotation = Some(rotation.clamp(-1080.0, 1080.0) as f32);
            }
        }
        if let Err(err) = trial.validate() {
            self.status = Self::validation_message(err);
            return;
        }
        self.project = trial;
        self.bump_rev();
    }

    // -- keyframes --------------------------------------------------------------

    fn motion_value_at(&self, clip: &vicut_core::Clip, prop: vicut_core::AnimProp) -> f32 {
        let m = vicut_core::resolve_motion(
            clip.start,
            &clip.keyframes,
            &clip.transform,
            MediaTime::from_ticks(self.timeline.playhead_ticks),
        );
        match prop {
            vicut_core::AnimProp::Opacity => m.opacity,
            vicut_core::AnimProp::Scale => m.scale,
            vicut_core::AnimProp::ScaleX => m.scale_x,
            vicut_core::AnimProp::ScaleY => m.scale_y,
            vicut_core::AnimProp::X => m.x,
            vicut_core::AnimProp::Y => m.y,
            vicut_core::AnimProp::Rotation => m.rotation,
            vicut_core::AnimProp::AnchorX => m.anchor_x,
            vicut_core::AnimProp::AnchorY => m.anchor_y,
        }
    }

    /// Toggle a keyframe for `prop` at the playhead (add with the
    /// currently resolved value, or delete the existing one). One undo.
    pub fn toggle_keyframe_at_playhead(
        &mut self,
        track: &str,
        clip: &str,
        prop: vicut_core::AnimProp,
    ) -> Result<(), String> {
        let (rel, _value, existing_id) = {
            let c = self
                .clip_ref(track, clip)
                .ok_or_else(|| "clip not found".to_string())?;
            let rel = (self.timeline.playhead_ticks - c.start.as_ticks())
                .clamp(0, c.duration.as_ticks().max(0));
            let value = self.motion_value_at(c, prop);
            let existing = c
                .keyframes
                .iter()
                .find(|k| k.prop == prop && k.time.as_ticks() == rel)
                .map(|k| k.id.clone());
            (rel, value, existing)
        };
        if let Some(id) = existing_id {
            return self.mutate_clip(track, clip, "Keyframe deleted.".to_string(), move |c| {
                c.delete_keyframe(&id).is_ok()
            });
        }
        let value = {
            let c = self
                .clip_ref(track, clip)
                .ok_or_else(|| "clip not found".to_string())?;
            self.motion_value_at(c, prop)
        };
        let kf = vicut_core::Keyframe {
            id: self.next_id("kf"),
            prop,
            time: MediaTime::from_ticks(rel),
            value,
            easing: vicut_core::Easing::Linear,
        };
        {
            let c = self
                .clip_ref(track, clip)
                .ok_or_else(|| "clip not found".to_string())?;
            let mut trial = c.clone();
            trial
                .add_keyframe(kf.clone())
                .map_err(Self::validation_message)?;
        }
        self.mutate_clip(track, clip, "Keyframe added.".to_string(), move |c| {
            c.add_keyframe(kf).is_ok()
        })
    }

    pub fn delete_keyframe_by_id(
        &mut self,
        track: &str,
        clip: &str,
        keyframe_id: &str,
    ) -> Result<(), String> {
        let id = keyframe_id.to_string();
        self.mutate_clip(track, clip, "Keyframe deleted.".to_string(), move |c| {
            c.delete_keyframe(&id).is_ok()
        })
    }

    fn next_easing(easing: vicut_core::Easing) -> vicut_core::Easing {
        use vicut_core::Easing;
        let all = [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::Step,
            Easing::EaseInCubic,
            Easing::EaseOutCubic,
            Easing::EaseInOutCubic,
            Easing::Smooth,
            Easing::Bezier {
                x1: 0.42,
                y1: 0.0,
                x2: 0.58,
                y2: 1.0,
            },
        ];
        all.iter()
            .position(|candidate| *candidate == easing)
            .map(|index| all[(index + 1) % all.len()])
            .unwrap_or(Easing::Linear)
    }

    pub fn cycle_keyframe_easing(
        &mut self,
        track: &str,
        clip: &str,
        keyframe_id: &str,
    ) -> Result<(), String> {
        let current = self
            .clip_ref(track, clip)
            .and_then(|c| c.keyframes.iter().find(|k| k.id == keyframe_id))
            .map(|k| k.easing)
            .ok_or_else(|| "keyframe not found".to_string())?;
        let next = Self::next_easing(current);
        let id = keyframe_id.to_string();
        self.mutate_clip(
            track,
            clip,
            "Keyframe easing updated.".to_string(),
            move |c| c.set_keyframe_easing(&id, next).is_ok(),
        )
    }

    // -- link groups / trim modes / markers / tracks ---------------------------

    pub fn link_selected_clips(&mut self) -> Result<(), String> {
        let refs = self.selected_clip_refs();
        if refs.len() < 2 {
            return Err("select at least two clips to link".to_string());
        }
        let group = self.next_id("link");
        let saved_future = self.checkpoint();
        for (track, clip) in &refs {
            if let Err(err) = self
                .project
                .set_clip_link_group(track, clip, Some(group.clone()))
            {
                self.rollback(saved_future);
                return Err(Self::validation_message(err));
            }
        }
        self.dirty = true;
        self.status = format!("Linked {} clips.", refs.len());
        self.bump_rev();
        Ok(())
    }

    pub fn unlink_selected_clips(&mut self) -> Result<(), String> {
        let linked: Vec<(String, String)> = self
            .selected_clip_refs()
            .into_iter()
            .filter(|(track, clip)| {
                self.clip_ref(track, clip)
                    .is_some_and(|c| c.link_group_id.is_some())
            })
            .collect();
        if linked.is_empty() {
            return Err("selection is not linked".to_string());
        }
        let saved_future = self.checkpoint();
        for (track, clip) in &linked {
            if let Err(err) = self.project.set_clip_link_group(track, clip, None) {
                self.rollback(saved_future);
                return Err(Self::validation_message(err));
            }
        }
        self.dirty = true;
        self.status = format!("Unlinked {} clips.", linked.len());
        self.bump_rev();
        Ok(())
    }

    /// Project-level op with one checkpoint (trim modes, track moves):
    /// apply on a trial clone first so a refusal never journals.
    fn mutate_project_op(
        &mut self,
        status: &str,
        apply: impl FnOnce(&mut Project) -> Result<(), vicut_core::ValidationError>,
    ) -> Result<(), String> {
        let mut trial = self.project.clone();
        apply(&mut trial).map_err(Self::validation_message)?;
        trial.validate().map_err(Self::validation_message)?;
        let _saved_future = self.checkpoint();
        self.project = trial;
        self.dirty = true;
        self.status = status.to_string();
        self.bump_rev();
        Ok(())
    }

    pub fn ripple_trim_clip_start(
        &mut self,
        track: &str,
        clip: &str,
        new_start_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Ripple trim updated.", |p| {
            p.ripple_trim_start(track, clip, MediaTime::from_ticks(new_start_ticks))
        })
    }

    pub fn ripple_trim_clip_end(
        &mut self,
        track: &str,
        clip: &str,
        new_end_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Ripple trim updated.", |p| {
            p.ripple_trim_end(track, clip, MediaTime::from_ticks(new_end_ticks))
        })
    }

    pub fn roll_edit_at(
        &mut self,
        track: &str,
        left_clip: &str,
        boundary_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Roll edit updated.", |p| {
            p.roll_edit(track, left_clip, MediaTime::from_ticks(boundary_ticks))
        })
    }

    pub fn slip_clip_by(
        &mut self,
        track: &str,
        clip: &str,
        delta_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Slip updated.", |p| p.slip_clip(track, clip, delta_ticks))
    }

    pub fn slide_clip_by(
        &mut self,
        track: &str,
        clip: &str,
        delta_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_project_op("Slide updated.", |p| p.slide_clip(track, clip, delta_ticks))
    }

    pub fn ripple_delete_clip(&mut self, track: &str, clip: &str) -> Result<(), String> {
        self.mutate_project_op("Ripple deleted clip.", |p| p.ripple_delete(track, clip))
    }

    pub fn move_track_by(&mut self, track: &str, direction: i32) -> Result<(), String> {
        self.mutate_project_op("Track moved.", |p| p.move_track(track, direction))
    }

    pub fn go_to_next_marker(&mut self) {
        match self
            .project
            .next_marker(MediaTime::from_ticks(self.timeline.playhead_ticks))
        {
            Some(marker) => {
                let (ticks, name) = (marker.time.as_ticks(), marker.name.clone());
                self.seek(ticks);
                self.status = format!("Marker: {name}");
            }
            None => self.status = "No later marker.".to_string(),
        }
    }

    pub fn go_to_prev_marker(&mut self) {
        match self
            .project
            .prev_marker(MediaTime::from_ticks(self.timeline.playhead_ticks))
        {
            Some(marker) => {
                let (ticks, name) = (marker.time.as_ticks(), marker.name.clone());
                self.seek(ticks);
                self.status = format!("Marker: {name}");
            }
            None => self.status = "No earlier marker.".to_string(),
        }
    }

    // -- crash-recovery journal ---------------------------------------------------

    fn recovery_path(&self) -> PathBuf {
        AppSettings::settings_path()
            .parent()
            .map(|parent| parent.join("recovery.json"))
            .unwrap_or_else(|| PathBuf::from("recovery.json"))
    }

    /// Snapshot the dirty document for crash recovery (best-effort
    /// auxiliary file; failures surface once in the status line).
    pub fn write_recovery_journal(&mut self) {
        if !self.dirty {
            return;
        }
        let path = self.recovery_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::write(&path, self.to_json()).is_err() {
            self.status = "Crash-recovery journal could not be written.".to_string();
        }
    }

    fn clear_recovery_journal(&self) {
        // Best-effort: the journal is auxiliary; a failed delete only
        // means a stale snapshot may be offered next launch, where the
        // saved file (if any) still wins via explicit open.
        let _ = std::fs::remove_file(self.recovery_path());
    }

    /// Queue a background proxy transcode for a freshly imported video
    /// asset. Proxies are offline accelerators only — never on the
    /// playback path — and failures surface on the status line.
    pub fn maybe_enqueue_proxy(&mut self, path: &Path) {
        // Already proxied: importing the same file twice must not queue
        // a second transcode. (An in-flight transcode is not deduped
        // here; ProxyManager replaces the record on completion.)
        if self
            .proxy_manager
            .as_ref()
            .is_some_and(|manager| manager.proxy_for(path).is_some())
        {
            return;
        }
        // Surface a previous attempt's failure once per import instead
        // of silently re-queuing behind it.
        let previous_failure = self
            .proxy_manager
            .as_ref()
            .and_then(|manager| manager.last_error(path));
        if let Some(previous) = previous_failure {
            self.status = format!("Previous proxy attempt failed: {previous}");
        }
        if self.proxy_manager.is_none() {
            // Proxies are an optional offline accelerator: without FFmpeg
            // binaries there is nothing to transcode with until the
            // Phase 6 native encoder. Skipping creation silently is
            // correct here — playback is never affected, and claiming
            // "unavailable" on every import would be noise.
            let Ok(bins) = self.media_binaries() else {
                return;
            };
            self.proxy_manager = Some(Arc::new(vicut_media::ProxyManager::new(
                self.settings.proxy_cap_bytes(),
                Arc::new(vicut_media::FfmpegProxyTranscoder::new(bins)),
            )));
        }
        if let Some(manager) = &self.proxy_manager
            && let Err(err) = manager.enqueue(path, 640)
        {
            self.status = format!("Proxy queue: {err}");
        }
    }

    /// Total bytes of completed proxy files under management, if the
    /// proxy feature has been activated (Settings shows the usage).
    pub fn proxy_usage_bytes(&self) -> Option<u64> {
        self.proxy_manager
            .as_ref()
            .map(|manager| manager.disk_usage_bytes())
    }

    /// Autosave when an interval is configured, the document is dirty, and
    /// a file path exists. Failures surface on the status line.
    pub fn maybe_autosave(&mut self) {
        // Recovery journaling runs on a 60s floor even when file
        // autosave is off, so a crash never loses more than a minute.
        let secs = self.settings.autosave_interval_secs;
        let interval = if secs == 0 { 60 } else { secs };
        if self.last_autosave.elapsed().as_secs() < u64::from(interval) {
            return;
        }
        self.last_autosave = Instant::now();
        if self.dirty {
            self.write_recovery_journal();
        }
        if secs != 0
            && self.dirty
            && let Some(path) = self.file_path.clone()
        {
            if let Err(message) = self.save_file(&path) {
                self.status = format!("Autosave failed: {message}");
            }
        }
    }

    /// Convert one decoded BGRA frame into a GPUI `RenderImage`. GPUI stores
    /// frames as BGRA internally, so the decoder's bytes pass through
    /// unchanged (no channel swap).
    fn decoded_to_image(frame: vicut_media::DecodedFrame) -> Option<Arc<RenderImage>> {
        let buffer = ImageBuffer::from_raw(frame.width, frame.height, frame.bgra)?;
        Some(Arc::new(RenderImage::new(vec![ImageFrame::new(buffer)])))
    }

    /// Draw video scopes (RGB histogram, luma waveform, vectorscope) into
    /// one 256x192 image for the preview scopes panel. Pure CPU drawing
    /// from the compositor's bins; called only when the scopes Arc
    /// changes, never per render().
    fn scopes_to_image(scopes: &vicut_engine_api::Scopes) -> Option<Arc<RenderImage>> {
        const W: u32 = 256;
        const H: u32 = 192;
        let mut buffer = ImageBuffer::from_pixel(W, H, image::Rgba([16, 18, 30, 255]));
        let mut plot = |x: u32, y: u32, color: [u8; 3]| {
            if x < W && y < H {
                buffer.put_pixel(x, y, image::Rgba([color[0], color[1], color[2], 255]));
            }
        };
        // RGB histogram: columns of 1 px, shared peak, baseline y=72.
        let peak = scopes
            .rgb_hist
            .iter()
            .flatten()
            .copied()
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let channel_colors: [[u8; 3]; 3] = [[239, 68, 68], [34, 197, 94], [59, 130, 246]];
        for x in 0..256u32 {
            for (ch, color) in channel_colors.iter().enumerate() {
                let value = scopes.rgb_hist[ch][x as usize] as f32 / peak;
                let bar = (value * 56.0).round() as i64;
                for dy in 0..bar {
                    plot(x, (72 - dy) as u32, *color);
                }
            }
        }
        // Luma waveform: 64 luma columns x 64 bands, intensity by count.
        for col in 0..64u32 {
            for band in 0..64u32 {
                let count = scopes.waveform[col as usize][band as usize];
                if count == 0 {
                    continue;
                }
                let shade = (220.0 * (count as f32).sqrt() / 16.0).clamp(40.0, 220.0) as u8;
                plot(4 + col, 80 + (63 - band), [shade, shade, shade]);
            }
        }
        // Vectorscope: 64x64 bins centered in the right third.
        for u in 0..64u32 {
            for v in 0..64u32 {
                let count = scopes.vectorscope[u as usize][v as usize];
                if count == 0 {
                    continue;
                }
                let shade = (220.0 * (count as f32).sqrt() / 16.0).clamp(40.0, 220.0) as u8;
                plot(164 + u, 80 + (63 - v), [shade, shade, 255]);
            }
        }
        Some(Arc::new(RenderImage::new(vec![ImageFrame::new(buffer)])))
    }

    /// Fold a background-decoded thumbnail into the asset table. Display-only
    /// (bin preview): deliberately does NOT bump `rev`, which keys the
    /// decoded preview composite on `(playhead, rev)` — thumbnails don't affect it.
    pub fn apply_thumbnail_result(
        &mut self,
        asset_id: &str,
        frame: vicut_media::DecodedFrame,
    ) -> bool {
        let Some(image) = Self::decoded_to_image(frame) else {
            return false;
        };
        let Some(asset) = self.assets.iter_mut().find(|a| a.id == asset_id) else {
            return false;
        };
        asset.thumbnail = Some(image);
        true
    }

    /// Fold background-decoded waveform peaks into the asset table.
    /// Display-only (timeline strips); no `rev` bump, see above.
    pub fn apply_waveform_result(&mut self, asset_id: &str, peaks: Vec<f32>) -> bool {
        let Some(asset) = self.assets.iter_mut().find(|a| a.id == asset_id) else {
            return false;
        };
        asset.waveform = Some(peaks);
        true
    }

    #[must_use]
    pub fn asset(&self, asset_id: &str) -> Option<&DesktopAsset> {
        self.assets.iter().find(|a| a.id == asset_id)
    }

    // -- timeline edits (each is one journal entry) ----------------------------

    fn validation_message(err: ValidationError) -> String {
        err.to_string()
    }

    /// Place the asset on the timeline: picture lanes for video/stills,
    /// audio lanes for audio (creating one when needed), at the lane end.
    pub fn add_clip_for_asset(&mut self, asset_id: &str) -> Result<String, String> {
        let asset = self
            .asset(asset_id)
            .ok_or_else(|| format!("unknown asset: {asset_id}"))?
            .clone();
        let track_id = match asset.kind {
            MediaKind::Video | MediaKind::Image => self.project.tracks.main.id.clone(),
            MediaKind::Audio => self
                .project
                .tracks
                .audio
                .first()
                .map(|t| t.id.clone())
                .unwrap_or_default(),
        };
        let saved_future = self.checkpoint();
        // Both fallible steps run inside one outcome so any failure rolls
        // the checkpoint back (past AND redo stack), never journaling a
        // phantom entry for an edit that did not happen.
        let outcome = (|| -> Result<String, String> {
            let track_id = if track_id.is_empty() {
                let id = self.next_id("track");
                self.project
                    .add_track(id.clone(), TrackKind::Audio, "Audio")
                    .map_err(Self::validation_message)?;
                id
            } else {
                track_id
            };
            let start = self
                .project
                .tracks
                .find_track(&track_id)
                .map(|t| t.duration().as_ticks())
                .unwrap_or(0);
            let clip_id = self.next_id("clip");
            let clip = vicut_core::Clip {
                id: clip_id.clone(),
                track_id,
                name: asset.name.clone(),
                start: MediaTime::from_ticks(start),
                duration: MediaTime::from_ticks(asset.placement_duration()),
                source_in: MediaTime::ZERO,
                speed: 1.0,
                volume: 1.0,
                fade_in: MediaTime::ZERO,
                fade_out: MediaTime::ZERO,
                asset_id: Some(asset.id.clone()),
                keyframes: Vec::new(),
                effects: Vec::new(),
                transform: vicut_core::ClipTransform::default(),
                time_map: vicut_core::ClipTimeMap::default(),
                text: None,
                compound: None,
                adjustment: None,
                tracking: None,
                multicam: None,
                link_group_id: None,
                color_label: None,
            };
            // add_clip validates (overlap can only happen on corrupt lanes).
            self.project
                .add_clip(clip)
                .map_err(Self::validation_message)?;
            Ok(clip_id)
        })();
        match outcome {
            Ok(clip_id) => {
                self.timeline.select(&clip_id);
                self.dirty = true;
                self.status = format!("Placed {} on the timeline.", asset.name);
                Ok(clip_id)
            }
            Err(message) => {
                self.rollback(saved_future);
                Err(message)
            }
        }
    }

    pub fn split_clip_at(
        &mut self,
        track_id: &str,
        clip_id: &str,
        at_ticks: i64,
    ) -> Result<String, String> {
        let second_id = self.next_id("clip");
        let saved_future = self.checkpoint();
        match self.project.split_clip(
            track_id,
            clip_id,
            MediaTime::from_ticks(at_ticks),
            second_id.clone(),
        ) {
            Ok(()) => {
                // Both halves inherit web-only payloads (e.g. audioFx).
                self.extras.fork_clip(clip_id, &second_id);
                self.timeline.select(&second_id);
                self.dirty = true;
                self.status = "Split clip.".to_string();
                Ok(second_id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Razor at the playhead. A selected clip that crosses the playhead
    /// wins; otherwise the top clip under it is split (main → overlay →
    /// audio), so `S`/`B` behave like every NLE. One checkpoint either way.
    pub fn split_at_playhead(&mut self) -> Result<(), String> {
        let at = self.timeline.playhead_ticks;
        if !self.timeline.selection.is_empty() {
            let mut target = None;
            for clip_id in self.timeline.selection.clone() {
                if let Some((track_id, start, end)) = self.clip_location(&clip_id)
                    && at > start
                    && at < end
                {
                    target = Some((track_id, clip_id));
                    break;
                }
            }
            let Some((track_id, clip_id)) = target else {
                return Err("selected clip does not cross the playhead".to_string());
            };
            self.split_clip_at(&track_id, &clip_id, at)?;
            return Ok(());
        }
        match self.find_clip_at_playhead() {
            Some((track_id, clip_id)) => {
                self.split_clip_at(&track_id, &clip_id, at)?;
                Ok(())
            }
            None => Err("no clip under the playhead".to_string()),
        }
    }

    /// Host lane plus timeline bounds for a clip id, in deterministic
    /// paint order (main → overlays → audio lanes).
    fn clip_location(&self, clip_id: &str) -> Option<(String, i64, i64)> {
        [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .find_map(|track| {
                track
                    .clips
                    .iter()
                    .find(|clip| clip.id == clip_id)
                    .map(|clip| {
                        (
                            track.id.clone(),
                            clip.start.as_ticks(),
                            clip.end().as_ticks(),
                        )
                    })
            })
    }

    /// Sidecar ids of a compound clip's children, collected before the
    /// core removes the parent so their payloads can be dropped too.
    fn nested_compound_children(&self, track_id: &str, clip_id: &str) -> Vec<String> {
        self.project
            .tracks
            .find_track(track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == clip_id))
            .and_then(|clip| clip.compound.as_ref())
            .map(|compound| {
                compound
                    .clips
                    .iter()
                    .map(|child| child.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn find_clip_at_playhead(&self) -> Option<(String, String)> {
        let at = MediaTime::from_ticks(self.timeline.playhead_ticks);
        for track in [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
        {
            if let Some(clip) = track
                .clips
                .iter()
                .find(|c| at.as_ticks() >= c.start.as_ticks() && at.as_ticks() < c.end().as_ticks())
            {
                return Some((track.id.clone(), clip.id.clone()));
            }
        }
        None
    }

    pub fn move_clip(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_start_ticks: i64,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self
            .project
            .move_clip(track_id, clip_id, MediaTime::from_ticks(new_start_ticks))
        {
            Ok(()) => {
                self.dirty = true;
                self.status = "Moved clip.".to_string();
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn trim_clip_start(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_start_ticks: i64,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self.project.trim_clip_start(
            track_id,
            clip_id,
            MediaTime::from_ticks(new_start_ticks),
        ) {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn trim_clip_end(
        &mut self,
        track_id: &str,
        clip_id: &str,
        new_end_ticks: i64,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self
            .project
            .trim_clip_end(track_id, clip_id, MediaTime::from_ticks(new_end_ticks))
        {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn remove_clip(&mut self, track_id: &str, clip_id: &str) -> Result<(), String> {
        let nested = self.nested_compound_children(track_id, clip_id);
        let saved_future = self.checkpoint();
        match self.project.remove_clip(track_id, clip_id) {
            Ok(()) => {
                self.extras.drop_clip(clip_id);
                for child in nested {
                    self.extras.compound_child_extra.remove(&child);
                }
                self.timeline.clear_selection();
                self.dirty = true;
                self.status = "Deleted clip.".to_string();
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Clone-modify-validate-commit one clip property (inspector edits).
    ///
    /// The edit is applied to a clone and committed through
    /// `Track::update_clip`, which re-validates the clip against its siblings
    /// before replacing it — so an invalid combo (e.g. fades on a compound
    /// parent) rolls the undo checkpoint back instead of corrupting state.
    /// Locked tracks are refused before any checkpoint is taken. The closure
    /// returns whether anything actually changed; no-op edits are not
    /// journaled.
    fn mutate_clip(
        &mut self,
        track_id: &str,
        clip_id: &str,
        success_status: String,
        mutate: impl FnOnce(&mut vicut_core::Clip) -> bool,
    ) -> Result<(), String> {
        let track = self
            .project
            .tracks
            .find_track(track_id)
            .ok_or_else(|| format!("track {track_id} not found"))?;
        if track.locked {
            return Err(format!("track '{}' is locked", track.name));
        }
        let mut updated = track
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .cloned()
            .ok_or_else(|| format!("clip {clip_id} not found"))?;
        if !mutate(&mut updated) {
            return Ok(());
        }
        let saved_future = self.checkpoint();
        let result = self
            .project
            .tracks
            .find_track_mut(track_id)
            .ok_or_else(|| format!("track {track_id} not found"))
            .and_then(|track| track.update_clip(updated).map_err(Self::validation_message));
        match result {
            Ok(()) => {
                self.dirty = true;
                self.status = success_status;
                Ok(())
            }
            Err(message) => {
                self.rollback(saved_future);
                Err(message)
            }
        }
    }

    /// Set clip speed (core-valid range `(0, 100]`, UI-clamped to `[0.05, 100]`).
    pub fn set_clip_speed(
        &mut self,
        track_id: &str,
        clip_id: &str,
        speed: f32,
    ) -> Result<(), String> {
        if !speed.is_finite() || speed <= 0.0 {
            return Err("speed must be a positive number".to_string());
        }
        let speed = speed.clamp(0.05, 100.0);
        self.mutate_clip(
            track_id,
            clip_id,
            format!("Speed set to {speed:.2}×."),
            move |clip| {
                let changed = (clip.speed - speed).abs() > f32::EPSILON;
                clip.speed = speed;
                changed
            },
        )
    }

    /// Set clip volume (core-valid range `[0, 2]` = 0%..=200%).
    pub fn set_clip_volume(
        &mut self,
        track_id: &str,
        clip_id: &str,
        volume: f32,
    ) -> Result<(), String> {
        if !volume.is_finite() {
            return Err("volume must be a finite number".to_string());
        }
        let volume = volume.clamp(0.0, 2.0);
        self.mutate_clip(
            track_id,
            clip_id,
            format!("Volume set to {}%.", (volume * 100.0).round() as i64),
            move |clip| {
                let changed = (clip.volume - volume).abs() > f32::EPSILON;
                clip.volume = volume;
                changed
            },
        )
    }

    /// Set clip fade-in/fade-out (each clamped to `[0, clip duration]`).
    pub fn set_clip_fades(
        &mut self,
        track_id: &str,
        clip_id: &str,
        fade_in_ticks: i64,
        fade_out_ticks: i64,
    ) -> Result<(), String> {
        self.mutate_clip(
            track_id,
            clip_id,
            "Fades updated.".to_string(),
            move |clip| {
                let duration = clip.duration.as_ticks();
                let fade_in = MediaTime::from_ticks(fade_in_ticks.clamp(0, duration));
                let fade_out = MediaTime::from_ticks(fade_out_ticks.clamp(0, duration));
                let changed = clip.fade_in != fade_in || clip.fade_out != fade_out;
                clip.fade_in = fade_in;
                clip.fade_out = fade_out;
                changed
            },
        )
    }

    /// Set a clip's color grade (Exposure/Brightness/Contrast/Saturation/
    /// Temperature) as its effect stack. Non-grade effects are preserved;
    /// identity fields drop out of the stack entirely.
    pub fn set_clip_grade(
        &mut self,
        track_id: &str,
        clip_id: &str,
        grade: vicut_core::ColorGrade,
    ) -> Result<(), String> {
        if !grade.is_valid() {
            return Err(
                "grade values out of range (exposure ±3, brightness/contrast/saturation \
                 0..2, temperature ±1)"
                    .to_string(),
            );
        }
        let grade = grade.clamped();
        self.mutate_clip(
            track_id,
            clip_id,
            "Color grade updated.".to_string(),
            move |clip| {
                let changed = vicut_core::ColorGrade::from_effects(&clip.effects) != grade;
                clip.effects.retain(|effect| {
                    // Grade effects are replaced wholesale below. A param-less
                    // Tint is the grade tint (-1..1); a Tint carrying color
                    // params is a wash effect and survives.
                    !matches!(
                        effect.effect_type,
                        vicut_core::EffectType::Exposure
                            | vicut_core::EffectType::Brightness
                            | vicut_core::EffectType::Contrast
                            | vicut_core::EffectType::Saturate
                            | vicut_core::EffectType::Temperature
                            | vicut_core::EffectType::Highlights
                            | vicut_core::EffectType::Shadows
                            | vicut_core::EffectType::Whites
                            | vicut_core::EffectType::Blacks
                            | vicut_core::EffectType::Vibrance
                    ) && !(effect.effect_type == vicut_core::EffectType::Tint
                        && effect.params.is_none())
                });
                clip.effects.extend(grade.to_effects(clip_id));
                changed
            },
        )
    }

    /// Set (or clear, with `None`) a clip's inline 3D LUT. Replaces any
    /// existing Lut effect; other effects are preserved. One undo step.
    pub fn set_clip_lut(
        &mut self,
        track_id: &str,
        clip_id: &str,
        lut: Option<vicut_core::LutData>,
    ) -> Result<(), String> {
        if let Some(data) = &lut {
            let engine_lut = vicut_engine_api::Lut3d {
                size: data.size,
                data: data.table.clone(),
            };
            engine_lut.validate().map_err(|err| err.to_string())?;
            if data.size == 0 || data.table.len() != (data.size as usize).pow(3) * 3 {
                return Err("LUT table length does not match its size".to_string());
            }
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "3D LUT updated.".to_string(),
            move |clip| {
                let had_lut = clip
                    .effects
                    .iter()
                    .any(|effect| effect.effect_type == vicut_core::EffectType::Lut);
                clip.effects
                    .retain(|effect| effect.effect_type != vicut_core::EffectType::Lut);
                if let Some(data) = lut {
                    clip.effects.push(vicut_core::Effect {
                        id: format!("{clip_id}-lut"),
                        effect_type: vicut_core::EffectType::Lut,
                        amount: 1.0,
                        opacity: None,
                        mask: None,
                        params: Some(vicut_core::EffectParams {
                            lut: Some(data),
                            ..Default::default()
                        }),
                    });
                    true
                } else {
                    had_lut
                }
            },
        )
    }

    /// Attach (or detach) a mask on the clip's effects. The GPU preview
    /// applies the mask from the first masked effect; with no effects a
    /// mask needs a host, so an identity Exposure carries it.
    pub fn set_clip_mask(
        &mut self,
        track_id: &str,
        clip_id: &str,
        mask: Option<vicut_core::EffectMask>,
    ) -> Result<(), String> {
        if let Some(m) = &mask {
            if !m.feather.is_finite()
                || !(0.0..=1.0).contains(&m.feather)
                || !m.rotation.is_finite()
            {
                return Err("mask feather must be within 0..=1 and rotation finite".to_string());
            }
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "Mask updated.".to_string(),
            move |clip| {
                if let Some(mask) = mask {
                    if clip.effects.is_empty() {
                        clip.effects.push(vicut_core::Effect {
                            id: format!("{clip_id}-mask-host"),
                            effect_type: vicut_core::EffectType::Exposure,
                            amount: 0.0,
                            opacity: None,
                            mask: Some(mask),
                            params: None,
                        });
                    } else {
                        for effect in &mut clip.effects {
                            effect.mask = Some(mask.clone());
                        }
                    }
                    true
                } else {
                    let had = clip.effects.iter().any(|effect| effect.mask.is_some());
                    for effect in &mut clip.effects {
                        effect.mask = None;
                    }
                    had
                }
            },
        )
    }

    /// Set (or clear) the clip's chroma-key effect: similarity is the
    /// full-transparency distance, smoothness the soft edge, and the key
    /// color an optional `#RRGGBB` hex (green screen when unset).
    pub fn set_clip_chroma(
        &mut self,
        track_id: &str,
        clip_id: &str,
        chroma: Option<(f32, f32, Option<String>)>,
    ) -> Result<(), String> {
        if let Some((similarity, smoothness, _)) = &chroma {
            if !similarity.is_finite()
                || !(0.0..=1.0).contains(similarity)
                || !smoothness.is_finite()
                || !(0.0..=1.0).contains(smoothness)
            {
                return Err("chroma similarity and smoothness must be within 0..=1".to_string());
            }
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "Chroma key updated.".to_string(),
            move |clip| {
                let had = clip
                    .effects
                    .iter()
                    .any(|effect| effect.effect_type == vicut_core::EffectType::Chroma);
                clip.effects
                    .retain(|effect| effect.effect_type != vicut_core::EffectType::Chroma);
                if let Some((similarity, smoothness, key_hex)) = chroma {
                    clip.effects.push(vicut_core::Effect {
                        id: format!("{clip_id}-chroma"),
                        effect_type: vicut_core::EffectType::Chroma,
                        amount: similarity,
                        opacity: None,
                        mask: None,
                        params: Some(vicut_core::EffectParams {
                            color: key_hex,
                            smooth: Some(smoothness),
                            ..Default::default()
                        }),
                    });
                    true
                } else {
                    had
                }
            },
        )
    }

    /// Grade the first selected clip (Browser Effects presets).
    pub fn set_selected_grade(&mut self, grade: vicut_core::ColorGrade) -> Result<(), String> {
        let Some(clip_id) = self.timeline.selection.first().cloned() else {
            return Err("select a clip to grade it".to_string());
        };
        let (track_id, _, _) = self
            .clip_location(&clip_id)
            .ok_or_else(|| "selected clip no longer exists".to_string())?;
        self.set_clip_grade(&track_id, &clip_id, grade)
    }

    /// Replace a text clip's style. Validated before journaling so an
    /// invalid style never becomes an undo step.
    pub fn set_clip_text_style(
        &mut self,
        track_id: &str,
        clip_id: &str,
        style: vicut_core::TextStyle,
    ) -> Result<(), String> {
        if !vicut_core::validate_text_style(&style) {
            return Err(
                "invalid text style (font size 8..500px, position fractions 0..1, \
                 colors as #rrggbb)"
                    .to_string(),
            );
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "Text updated.".to_string(),
            move |clip| {
                let changed = clip.text.as_ref() != Some(&style);
                clip.text = Some(style);
                changed
            },
        )
    }

    /// Rotate a text clip's copy through the starter samples (the
    /// Inspector cycles content until a free-text input exists).
    pub fn cycle_clip_text(&mut self, track_id: &str, clip_id: &str) -> Result<(), String> {
        const SAMPLES: [&str; 6] = [
            "Title text",
            "Your name — Role",
            "Subtitle text",
            "VICUT",
            "My Video",
            "Episode 1",
        ];
        let track = self
            .project
            .tracks
            .find_track(track_id)
            .ok_or_else(|| format!("track {track_id} not found"))?;
        let clip = track
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .ok_or_else(|| format!("clip {clip_id} not found"))?;
        let Some(mut style) = clip.text.clone() else {
            return Err("selected clip has no text to cycle".to_string());
        };
        let index = SAMPLES
            .iter()
            .position(|sample| *sample == style.text)
            .map_or(0, |position| (position + 1) % SAMPLES.len());
        style.text = SAMPLES[index].to_string();
        self.set_clip_text_style(track_id, clip_id, style)
    }

    /// Insert a 3-second text clip from a preset at the playhead (first
    /// overlay lane when present, else main), nudged past any clips it
    /// would overlap. One undoable step.
    pub fn insert_text_preset(&mut self, kind: TextPresetKind) -> Result<String, String> {
        let style = match kind {
            TextPresetKind::Title => vicut_core::title_preset("Title text"),
            TextPresetKind::LowerThird => vicut_core::lower_third_preset("Your name — Role"),
            TextPresetKind::Subtitle => vicut_core::subtitle_preset("Subtitle text"),
        };
        let track_id = self
            .project
            .tracks
            .overlay
            .first()
            .map(|track| track.id.clone())
            .unwrap_or_else(|| self.project.tracks.main.id.clone());
        let duration = 360_000;
        let mut start = self.timeline.playhead_ticks.max(0);
        if let Some(track) = self.project.tracks.find_track(&track_id) {
            loop {
                let conflict = track
                    .clips
                    .iter()
                    .find(|c| start < c.end().as_ticks() && start + duration > c.start.as_ticks());
                match conflict {
                    Some(clip) => start = clip.end().as_ticks(),
                    None => break,
                }
            }
        }
        let clip_id = self.next_id("clip");
        let name: String = style.text.chars().take(24).collect();
        let clip = vicut_core::Clip {
            id: clip_id.clone(),
            track_id,
            name,
            start: MediaTime::from_ticks(start),
            duration: MediaTime::from_ticks(duration),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            fade_in: MediaTime::ZERO,
            fade_out: MediaTime::ZERO,
            asset_id: None,
            keyframes: Vec::new(),
            effects: Vec::new(),
            transform: vicut_core::ClipTransform::default(),
            time_map: vicut_core::ClipTimeMap::default(),
            text: Some(style),
            compound: None,
            adjustment: None,
            tracking: None,
            multicam: None,
            link_group_id: None,
            color_label: None,
        };
        let saved_future = self.checkpoint();
        match self.project.add_clip(clip) {
            Ok(()) => {
                self.timeline.select(&clip_id);
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = format!("Inserted {} text.", kind.label());
                Ok(clip_id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// The transition active under the playhead (id + duration ticks), for
    /// the Inspector's duration/remove controls.
    pub fn transition_at_playhead(&self) -> Option<(String, i64)> {
        let at = MediaTime::from_ticks(self.timeline.playhead_ticks);
        for track in crate::timeline_state::all_tracks(&self.project) {
            if let Some(resolved) =
                vicut_core::resolve_transition_at(track, &self.project.transitions, at)
            {
                return Some((
                    resolved.transition.id,
                    resolved.transition.duration.as_ticks(),
                ));
            }
        }
        None
    }

    /// Place a transition at the cut nearest the playhead (or, for Fade, a
    /// clip edge). Duration defaults to 0.5s, clamped to the neighbours'
    /// handles so creation succeeds wherever the core allows it. One
    /// undoable step; core rejection rolls back loudly.
    pub fn apply_transition_to_nearest_cut(
        &mut self,
        kind: vicut_core::TransitionType,
    ) -> Result<(), String> {
        let playhead = self.timeline.playhead_ticks;
        // (distance, track_id, cut tick, max duration the cut can hold)
        let mut best: Option<(i64, String, i64, i64)> = None;
        for track in crate::timeline_state::all_tracks(&self.project) {
            if track.kind == TrackKind::Audio || track.locked || track.muted || !track.visible {
                continue;
            }
            let mut sorted: Vec<&vicut_core::Clip> = track.clips.iter().collect();
            sorted.sort_by_key(|clip| clip.start.as_ticks());
            let mut candidates: Vec<(i64, i64)> = Vec::new();
            for pair in sorted.windows(2) {
                if pair[0].end().as_ticks() == pair[1].start.as_ticks() {
                    candidates.push((
                        pair[1].start.as_ticks(),
                        pair[0].duration.as_ticks().min(pair[1].duration.as_ticks()),
                    ));
                }
            }
            if kind == vicut_core::TransitionType::Fade {
                if let Some(first) = sorted.first() {
                    candidates.push((first.start.as_ticks(), first.duration.as_ticks()));
                }
                if let Some(last) = sorted.last() {
                    candidates.push((last.end().as_ticks(), last.duration.as_ticks()));
                }
            }
            for (at, max_duration) in candidates {
                let distance = (at - playhead).abs();
                if best
                    .as_ref()
                    .map_or(true, |(best_distance, _, _, _)| distance < *best_distance)
                {
                    best = Some((distance, track.id.clone(), at, max_duration));
                }
            }
        }
        let Some((_, track_id, at, max_duration)) = best else {
            return Err("no cut near the playhead to transition".to_string());
        };
        let duration = 60_000_i64.min(max_duration).max(1);
        let direction = matches!(
            kind,
            vicut_core::TransitionType::Wipe | vicut_core::TransitionType::Slide
        )
        .then_some(vicut_core::TransitionDirection::Left);
        let id = self.next_id("transition");
        let saved_future = self.checkpoint();
        match self.project.add_transition(
            id,
            &track_id,
            MediaTime::from_ticks(at),
            MediaTime::from_ticks(duration),
            kind,
            direction,
        ) {
            Ok(()) => {
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = format!("Added {kind:?} transition.");
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Grow/shrink a transition's duration by `delta_ticks` (clamped to
    /// 0.1s..2s). One undoable step.
    pub fn set_transition_duration(
        &mut self,
        transition_id: &str,
        delta_ticks: i64,
    ) -> Result<(), String> {
        let Some(current) = self
            .project
            .transitions
            .iter()
            .find(|transition| transition.id == transition_id)
            .map(|transition| transition.duration.as_ticks())
        else {
            return Err(format!("transition {transition_id} not found"));
        };
        let next = (current + delta_ticks).clamp(12_000, 240_000);
        if next == current {
            return Ok(());
        }
        let saved_future = self.checkpoint();
        match self.project.update_transition(
            transition_id,
            Some(MediaTime::from_ticks(next)),
            None,
            None,
            None,
        ) {
            Ok(()) => {
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = format!("Transition duration {:.1}s.", next as f64 / 120_000.0);
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Remove a transition by id. One undoable step.
    pub fn remove_transition_by_id(&mut self, transition_id: &str) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self.project.remove_transition(transition_id) {
            Ok(()) => {
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = "Removed transition.".to_string();
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Switch the project canvas to an aspect preset (16:9 / 9:16 / 1:1).
    /// Preview sizing derives from the project aspect and export settings
    /// come from the same fields, so both follow immediately. One
    /// undoable step.
    pub fn set_aspect_preset(&mut self, preset: vicut_core::AspectPreset) -> Result<(), String> {
        let (width, height) = preset.dimensions();
        if width == self.project.width && height == self.project.height {
            return Ok(());
        }
        self.checkpoint();
        self.project.width = width;
        self.project.height = height;
        self.dirty = true;
        self.video_stream = None;
        self.video_stream_key = None;
        self.preview_error = None;
        self.status = format!("Canvas {width}×{height} ({})", preset.label());
        Ok(())
    }

    /// Delete every selected clip as ONE undo step. Ids are resolved to
    /// their host lanes up front so the batch never journals half a delete;
    /// stale selections (clip already gone) are skipped.
    pub fn remove_selected(&mut self) -> Result<usize, String> {
        let targets = self.resolve_selection_targets()?;
        let saved_future = self.checkpoint();
        let mut removed = 0;
        for (track_id, clip_id) in &targets {
            let nested = self.nested_compound_children(track_id, clip_id);
            match self.project.remove_clip(track_id, clip_id) {
                Ok(()) => {
                    self.extras.drop_clip(clip_id);
                    for child in nested {
                        self.extras.compound_child_extra.remove(&child);
                    }
                    removed += 1;
                }
                Err(err) => {
                    self.rollback(saved_future);
                    return Err(Self::validation_message(err));
                }
            }
        }
        self.timeline.clear_selection();
        self.dirty = true;
        self.status = if removed == 1 {
            "Deleted clip.".to_string()
        } else {
            format!("Deleted {removed} clips.")
        };
        Ok(removed)
    }

    /// Delete the selection and close the gaps on each clip's own lane
    /// (`Project::ripple_delete` also shifts following transitions). One
    /// checkpoint for the whole batch.
    pub fn remove_selected_ripple(&mut self) -> Result<usize, String> {
        let targets = self.resolve_selection_targets()?;
        let saved_future = self.checkpoint();
        let mut removed = 0;
        for (track_id, clip_id) in &targets {
            let nested = self.nested_compound_children(track_id, clip_id);
            match self.project.ripple_delete(track_id, clip_id) {
                Ok(()) => {
                    self.extras.drop_clip(clip_id);
                    for child in nested {
                        self.extras.compound_child_extra.remove(&child);
                    }
                    removed += 1;
                }
                Err(err) => {
                    self.rollback(saved_future);
                    return Err(Self::validation_message(err));
                }
            }
        }
        self.timeline.clear_selection();
        self.dirty = true;
        self.status = format!("Ripple-deleted {removed} clip(s).");
        Ok(removed)
    }

    /// Duplicate the first selected clip directly after its end on the same
    /// lane (one checkpoint). Overlaps/locked lanes surface the validator
    /// message and roll the checkpoint back.
    pub fn duplicate_selected(&mut self) -> Result<String, String> {
        let Some(original_id) = self.timeline.selection.first().cloned() else {
            return Err("nothing selected".to_string());
        };
        let Some((track_id, _, _)) = self.clip_location(&original_id) else {
            return Err("selected clip is no longer on the timeline".to_string());
        };
        let Some(original) = self
            .project
            .tracks
            .find_track(&track_id)
            .and_then(|track| track.clips.iter().find(|clip| clip.id == original_id))
            .cloned()
        else {
            return Err("selected clip is no longer on the timeline".to_string());
        };
        let new_id = self.next_id("clip");
        let start = original.end();
        let mut copy = original.clone();
        copy.id = new_id.clone();
        copy.name = format!("{} copy", original.name);
        copy.start = start;
        let saved_future = self.checkpoint();
        match self.project.add_clip(copy) {
            Ok(()) => {
                self.extras.fork_clip(&original_id, &new_id);
                self.timeline.select(&new_id);
                self.dirty = true;
                self.status = "Duplicated clip.".to_string();
                Ok(new_id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    /// Selected clip ids resolved to host lanes (skipping ids that are no
    /// longer anywhere in the project).
    fn resolve_selection_targets(&self) -> Result<Vec<(String, String)>, String> {
        if self.timeline.selection.is_empty() {
            return Err("nothing selected".to_string());
        }
        let targets: Vec<(String, String)> = self
            .timeline
            .selection
            .iter()
            .filter_map(|clip_id| {
                self.clip_location(clip_id)
                    .map(|(track_id, _, _)| (track_id, clip_id.clone()))
            })
            .collect();
        if targets.is_empty() {
            return Err("nothing selected".to_string());
        }
        Ok(targets)
    }

    pub fn set_track_flags(
        &mut self,
        track_id: &str,
        muted: Option<bool>,
        locked: Option<bool>,
        visible: Option<bool>,
        solo: Option<bool>,
    ) -> Result<(), String> {
        let saved_future = self.checkpoint();
        match self
            .project
            .set_track_flags(track_id, muted, locked, visible, solo)
        {
            Ok(()) => {
                self.dirty = true;
                Ok(())
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }

    pub fn add_marker_at_playhead(&mut self, name: Option<String>) {
        let id = self.next_id("marker");
        let at = MediaTime::from_ticks(self.timeline.playhead_ticks);
        let saved_future = self.checkpoint();
        match self.project.add_marker(id.clone(), at, name) {
            Ok(()) => {
                self.dirty = true;
                self.status = format!("Marker {id} added.");
            }
            Err(err) => {
                self.rollback(saved_future);
                self.status = Self::validation_message(err);
            }
        }
    }

    // -- transport -------------------------------------------------------------

    #[must_use]
    pub fn duration_ticks(&self) -> i64 {
        project_duration_ticks(&self.project)
    }

    pub fn seek(&mut self, ticks: i64) {
        let duration = self.duration_ticks();
        self.timeline.seek(ticks, duration);
        // Explicit seeks always re-buffer audio from the new position.
        self.audio_chunk_start = i64::MIN;
        self.audio_chunk_end = i64::MIN;
        // …and invalidate the sequential video stream (reopens at the
        // new playhead on the next playback tick).
        self.video_stream = None;
        self.video_stream_key = None;
    }

    /// Jump ±1 second (transport shortcut; clamped to the timeline).
    pub fn seek_by_seconds(&mut self, seconds: i64) {
        self.seek(self.timeline.playhead_ticks + seconds * 120_000);
    }

    pub fn step_frames(&mut self, frames: i64) {
        let duration = self.duration_ticks();
        self.timeline
            .step_frames(frames, self.project.fps, duration);
        self.audio_chunk_start = i64::MIN;
        self.audio_chunk_end = i64::MIN;
        self.video_stream = None;
        self.video_stream_key = None;
    }

    pub fn seek_to_start(&mut self) {
        self.seek(0);
    }

    pub fn seek_to_end(&mut self) {
        self.seek(self.duration_ticks());
    }

    pub fn toggle_play(&mut self) {
        if self.duration_ticks() <= 0 {
            self.status = "Nothing to play — the timeline is empty.".to_string();
            return;
        }
        self.playing = !self.playing;
        self.last_playback_at = self.playing.then(Instant::now);
        if !self.playing {
            // Pause in place: the buffered chunk and sink survive, so
            // resuming is instant and sample-accurate.
            self.pause_audio_playback();
        }
        if self.playing && self.timeline.playhead_ticks >= self.duration_ticks() {
            self.seek(0);
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.last_playback_at = None;
        self.stop_audio_playback();
    }

    /// Advance the playhead by `delta_ticks` (driven by the UI ticker while
    /// playing). Stops at the end, like the web transport.
    pub fn advance(&mut self, delta_ticks: i64) {
        if !self.playing {
            return;
        }
        let duration = self.duration_ticks();
        let next = self.timeline.playhead_ticks + delta_ticks;
        if next >= duration {
            if self.loop_playback {
                self.timeline.seek(0, duration);
                self.stop_audio_playback();
            } else {
                self.timeline.seek(duration, duration);
                self.playing = false;
                self.last_playback_at = None;
                self.stop_audio_playback();
            }
        } else {
            self.timeline.seek(next, duration);
        }
    }

    pub fn go_to_prev_edit(&mut self) {
        let at = self.timeline.playhead_ticks;
        if let Some(point) = crate::timeline_state::prev_edit_point(&self.project, at) {
            self.seek(point);
        }
    }

    pub fn go_to_next_edit(&mut self) {
        let at = self.timeline.playhead_ticks;
        if let Some(point) = crate::timeline_state::next_edit_point(&self.project, at) {
            self.seek(point);
        }
    }

    // -- live audio playback ---------------------------------------------------

    /// Collect the audible clips as mix segments: solo-respecting, muted
    /// tracks excluded, video lanes only when visible, missing/unresolved
    /// assets skipped. Compound children are expanded (parent fades are
    /// forbidden by core validation, so children carry no fades); multicam
    /// uses the angle active at the clip start.
    pub fn collect_audio_segments(&self) -> Vec<AudioMixSegment> {
        let any_solo = std::iter::once(&self.project.tracks.main)
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .any(|t| t.solo);
        let audible = |track: &vicut_core::Track| track.solo || (!track.muted && !any_solo);
        let mut segments = Vec::new();
        for track in
            std::iter::once(&self.project.tracks.main).chain(self.project.tracks.overlay.iter())
        {
            if track.visible && audible(track) {
                for clip in &track.clips {
                    segments.extend(self.clip_audio_segments(clip));
                }
            }
        }
        for track in &self.project.tracks.audio {
            if audible(track) {
                for clip in &track.clips {
                    segments.extend(self.clip_audio_segments(clip));
                }
            }
        }
        segments
    }

    fn clip_audio_segments(&self, clip: &vicut_core::Clip) -> Vec<AudioMixSegment> {
        let asset_path = |asset_id: &str| -> Option<PathBuf> {
            self.assets
                .iter()
                .find(|a| {
                    a.id == asset_id && !a.missing && a.has_audio && a.kind != MediaKind::Image
                })
                .map(|a| a.path.clone())
        };
        if let Some(compound) = &clip.compound {
            return vicut_core::expand_compound(clip.start, clip.duration, &compound.clips)
                .iter()
                .filter_map(|child| {
                    let path = asset_path(child.asset_id.as_ref()?)?;
                    Some(AudioMixSegment {
                        path,
                        timeline_start_ticks: child.start.as_ticks(),
                        duration_ticks: child.duration.as_ticks(),
                        source_in_ticks: child.source_in.as_ticks(),
                        speed: child.speed as f64,
                        volume: child.volume,
                        fade_in_ticks: 0,
                        fade_out_ticks: 0,
                    })
                })
                .collect();
        }
        let (asset_id, source_in) = match clip
            .multicam
            .as_ref()
            .and_then(vicut_core::resolve_multicam_source)
        {
            Some(angle) => match &angle.asset_id {
                Some(id) => (id.clone(), angle.source_in),
                None => return Vec::new(),
            },
            None => match &clip.asset_id {
                Some(id) => (id.clone(), clip.source_in),
                None => return Vec::new(),
            },
        };
        let Some(path) = asset_path(&asset_id) else {
            return Vec::new();
        };
        vec![AudioMixSegment {
            path,
            timeline_start_ticks: clip.start.as_ticks(),
            duration_ticks: clip.duration.as_ticks(),
            source_in_ticks: source_in.as_ticks(),
            speed: clip.speed as f64,
            volume: clip.volume,
            fade_in_ticks: clip.fade_in.as_ticks(),
            fade_out_ticks: clip.fade_out.as_ticks(),
        }]
    }

    /// Start a fresh audio chunk at the playhead (10s window, range
    /// decodes). Decoding/mixing runs on the background executor; the
    /// generation token discards stale results. Called only on play,
    /// explicit seeks (chunk invalidated), edits, and loop wraps —
    /// never per forward tick (see `after_playhead_move`).
    pub fn start_audio_playback(&mut self, cx: &mut Context<Self>) {
        if !self.playing || self.audio_start_pending {
            return;
        }
        let window_start = self.timeline.playhead_ticks;
        let window_end = (window_start + AUDIO_CHUNK_TICKS)
            .min(self.duration_ticks())
            .max(window_start);
        if window_end <= window_start {
            return;
        }
        self.audio_start_pending = true;
        self.queue_audio_window(cx, window_start, window_end, AudioQueueMode::Replace);
    }

    /// Decode+mix one timeline window on the background executor and queue
    /// it into the engine per `mode`. Per-asset range decodes (only the
    /// source span this window reads) keep RAM and startup latency
    /// proportional to the window, not the whole file.
    fn queue_audio_window(
        &mut self,
        cx: &mut Context<Self>,
        window_start: i64,
        window_end: i64,
        mode: AudioQueueMode,
    ) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        let play_gen = self.audio_gen;
        let captured_chunk_start = self.audio_chunk_start;
        let window_duration = window_end - window_start;
        let segments = self.collect_audio_segments();
        if segments.is_empty() {
            if mode == AudioQueueMode::Replace {
                self.status = "No audible audio at the playhead.".to_string();
            }
            self.audio_start_pending = false;
            self.audio_prefetch_pending = false;
            if mode == AudioQueueMode::Append {
                // Nothing audible ahead either: extend silently so the
                // ticker does not re-decide every frame.
                self.audio_chunk_end = window_end;
            }
            return;
        }
        let cache = self.audio_cache.clone();
        // Native (symphonia) decoding needs no FFmpeg binaries; only the
        // explicit FFmpeg fallback does.
        let native_enabled = self.settings.native_decode_enabled();
        let bins = self.media_binaries().ok();
        if bins.is_none() && !native_enabled {
            self.status =
                "Audio unavailable: FFmpeg not found and native decode is disabled in Settings."
                    .to_string();
            self.audio_start_pending = false;
            self.audio_prefetch_pending = false;
            return;
        }
        let bg = cx.background_executor().spawn(async move {
            let mut decoded: std::collections::HashMap<PathBuf, DecodedAudio> =
                std::collections::HashMap::new();
            let mut errors: Vec<String> = Vec::new();
            for seg in &segments {
                if decoded.contains_key(&seg.path) {
                    continue;
                }
                // Only the source span this window actually reads.
                let (src_start, src_end) =
                    needed_source_range(&segments, &seg.path, window_start, window_end);
                let cached = cache
                    .lock()
                    .ok()
                    .and_then(|mut c| c.get(&seg.path, AUDIO_SAMPLE_RATE, src_start).cloned());
                let audio = match cached {
                    Some(audio) => audio,
                    None => match decode_audio_range_auto(
                        bins.as_ref(),
                        &seg.path,
                        AUDIO_SAMPLE_RATE,
                        src_start,
                        (src_end - src_start).max(0),
                        native_enabled,
                    ) {
                        Ok(audio) => {
                            if let Ok(mut c) = cache.lock() {
                                c.put(&seg.path, AUDIO_SAMPLE_RATE, src_start, audio.clone());
                            }
                            audio
                        }
                        Err(err) => {
                            // Skip the failed segment and mix what decodes;
                            // one silent/corrupt file must not mute playback.
                            errors.push(format!("{}: {err}", seg.path.display()));
                            continue;
                        }
                    },
                };
                decoded.insert(seg.path.clone(), audio);
            }
            let pairs: Vec<(&AudioMixSegment, &DecodedAudio)> = segments
                .iter()
                .filter_map(|s| decoded.get(&s.path).map(|a| (s, a)))
                .collect();
            if pairs.is_empty() {
                let reason = if errors.is_empty() {
                    "no audio could be decoded".to_string()
                } else {
                    errors.join("; ")
                };
                return Err(reason);
            }
            Ok::<Vec<f32>, String>(mix_audio_window(
                &pairs,
                window_start,
                window_duration,
                AUDIO_SAMPLE_RATE,
            ))
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = bg.await;
            weak.update(cx, |editor, _cx| {
                match mode {
                    AudioQueueMode::Replace => {
                        editor.audio_start_pending = false;
                        if editor.audio_gen != play_gen || !editor.playing {
                            return;
                        }
                        match result {
                            Ok(mut samples) if !samples.is_empty() => {
                                // The decode may have finished after the
                                // playhead moved inside the window: drop
                                // head samples already passed so audio
                                // stays aligned to the MasterClock base.
                                let playhead = editor.timeline.playhead_ticks;
                                let skip_ticks = (playhead - window_start).max(0);
                                let skip_samples = ((skip_ticks as usize)
                                    .saturating_mul(AUDIO_SAMPLE_RATE as usize)
                                    / 120_000)
                                    * 2;
                                if skip_samples >= samples.len() {
                                    editor.status = "Audio chunk already played (decode \
                                                     lagged behind the playhead)."
                                        .to_string();
                                    return;
                                }
                                if skip_samples > 0 {
                                    samples.drain(..skip_samples);
                                }
                                if editor.audio_engine.play_samples_at(
                                    samples,
                                    AUDIO_SAMPLE_RATE,
                                    2,
                                    playhead,
                                ) {
                                    editor.audio_chunk_start = window_start;
                                    editor.audio_chunk_end = window_end;
                                } else {
                                    editor.status =
                                        "Audio playback failed to start (no output device)."
                                            .to_string();
                                }
                            }
                            Ok(_) => {
                                editor.status = "No audible audio at the playhead.".to_string();
                            }
                            Err(message) => {
                                editor.status = format!("Audio unavailable: {message}");
                            }
                        }
                    }
                    AudioQueueMode::Append => {
                        editor.audio_prefetch_pending = false;
                        if editor.audio_gen != play_gen
                            || !editor.playing
                            || editor.audio_chunk_start != captured_chunk_start
                        {
                            return;
                        }
                        match result {
                            Ok(samples) if !samples.is_empty() => {
                                if editor
                                    .audio_engine
                                    .append_samples(samples, AUDIO_SAMPLE_RATE, 2)
                                {
                                    editor.audio_chunk_end = window_end;
                                } else {
                                    // Sink vanished: force a fresh chunk on
                                    // the next ticker decision.
                                    editor.audio_chunk_start = i64::MIN;
                                    editor.audio_chunk_end = i64::MIN;
                                }
                            }
                            Ok(_) => {
                                // Silent window ahead: extend the buffered
                                // range so we don't re-prefetch every tick.
                                editor.audio_chunk_end = window_end;
                            }
                            Err(message) => {
                                editor.status = format!("Audio unavailable: {message}");
                            }
                        }
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Ticker hook, called every frame while the transport runs. Acts
    /// only on chunk boundaries: resumes a paused sink, starts a fresh
    /// chunk when the playhead left the buffered window (play, explicit
    /// seek/edit — chunk invalidated in `seek` — loop wrap), or
    /// prefetches + appends the next chunk near the end. Normal forward
    /// ticks inside the buffered chunk do nothing: no decode storms, no
    /// generation bumps, no discarded in-flight decodes.
    pub fn after_playhead_move(&mut self, cx: &mut Context<Self>) {
        if !self.playing {
            return;
        }
        let playhead = self.timeline.playhead_ticks;
        if playhead >= self.audio_chunk_start && playhead < self.audio_chunk_end {
            // Inside the buffered chunk: keep audio flowing (also
            // un-pauses after a pause toggle; already-playing sinks
            // treat this as a no-op).
            self.audio_engine.resume();
        }
        match audio_action(
            playhead,
            self.audio_chunk_start,
            self.audio_chunk_end,
            self.audio_start_pending,
            self.audio_prefetch_pending,
        ) {
            AudioAction::None => {}
            AudioAction::StartChunk => self.start_audio_playback(cx),
            AudioAction::PrefetchNext => self.start_audio_prefetch(cx),
        }
    }

    /// Prefetch + append the chunk right after the buffered one.
    fn start_audio_prefetch(&mut self, cx: &mut Context<Self>) {
        if !self.playing || self.audio_prefetch_pending || self.audio_start_pending {
            return;
        }
        let window_start = self.audio_chunk_end;
        let window_end = (window_start + AUDIO_CHUNK_TICKS)
            .min(self.duration_ticks())
            .max(window_start);
        if window_end <= window_start {
            return;
        }
        self.audio_prefetch_pending = true;
        self.queue_audio_window(cx, window_start, window_end, AudioQueueMode::Append);
    }

    /// Pause in place (chunk + sink survive for an instant resume) and
    /// invalidate any in-flight decode.
    pub fn pause_audio_playback(&mut self) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        self.audio_start_pending = false;
        self.audio_prefetch_pending = false;
        self.audio_engine.pause();
    }

    /// Silence playback now and invalidate any in-flight mix.
    pub fn stop_audio_playback(&mut self) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        self.audio_chunk_start = i64::MIN;
        self.audio_chunk_end = i64::MIN;
        self.audio_start_pending = false;
        self.audio_prefetch_pending = false;
        // Loop wraps and edit-stops also invalidate the video stream;
        // dropping the last Arc kills its ffmpeg child via RAII.
        self.video_stream = None;
        self.video_stream_key = None;
        self.audio_engine.stop();
    }

    // -- preview + export -------------------------------------------------------

    #[must_use]
    pub fn preview_frame(&self) -> PreviewFrame {
        compose_preview(
            &self.project,
            &self.assets,
            MediaTime::from_ticks(self.timeline.playhead_ticks),
        )
    }

    /// `(playhead, rev)` needing a fresh decode, when a ready layer exists
    /// and no decode is already in flight for it. `None` while pending,
    /// when the current image already matches, or nothing is ready.
    #[must_use]
    pub fn preview_decode_key(&self) -> Option<(i64, u64)> {
        if self.preview_decode_pending {
            return None;
        }
        let key = (self.timeline.playhead_ticks, self.rev);
        if let Some((err_tick, err_rev, _)) = &self.preview_error
            && *err_tick == key.0
            && *err_rev == key.1
        {
            return None;
        }
        if let Some((tick, rev, _)) = &self.preview_image {
            if *tick == key.0 && *rev == key.1 {
                return None;
            }
            // While playing, a single-frame decode lands tens of
            // milliseconds late, so the last image stays acceptable for
            // one frame — never for 0.3s, which throttled playback to
            // ~3 preview updates per second (the stutter users saw).
            let one_frame = self.project.fps.ticks_per_frame().max(1);
            if self.playing && *rev == key.1 && (key.0 - *tick).abs() <= one_frame {
                return None;
            }
        }
        if self.playing {
            // A valid sequential stream feeds this playhead directly from
            // the playback pump; never spawn a competing per-frame decode.
            let frame = self.preview_frame();
            if let Some((path, source_tick, _)) = self.stream_candidate(&frame)
                && self.stream_is_current(&path, self.timeline.playhead_ticks, source_tick)
            {
                return None;
            }
        }
        self.preview_frame()
            .layers
            .iter()
            .any(|layer| layer.status == LayerStatus::Ready && layer.path.is_some())
            .then_some(key)
    }

    /// Preview canvas: project aspect, longest edge capped by the
    /// Settings > Performance preview resolution, even dimensions
    /// (never upscale).
    fn preview_canvas_size(&self) -> (u32, u32) {
        let project = &self.project;
        let (w, h) = if project.width == 0 || project.height == 0 {
            (1920, 1080)
        } else {
            (project.width, project.height)
        };
        let cap = self.settings.preview_max_width(w.max(h)) as f64;
        let scale = (cap / w.max(h) as f64).min(1.0);
        let even = |v: u32| ((v / 2) * 2).max(2);
        (
            even((w as f64 * scale).round() as u32),
            even((h as f64 * scale).round() as u32),
        )
    }

    /// (path, source tick, opacity) of the single ready layer eligible for
    /// the sequential playback stream, when playing: exactly one ready
    /// layer whose clip is plain (speed 1, no time map, no multicam or
    /// compound) so source time advances 1:1 with the playhead and stream
    /// frame indices map linearly to ticks. Everything else (paused
    /// scrubbing, multi-layer, retimed) keeps single-frame decode + LRU
    /// cache.
    fn stream_candidate(&self, frame: &PreviewFrame) -> Option<(PathBuf, i64, f32)> {
        if !self.playing {
            return None;
        }
        let mut ready = frame
            .layers
            .iter()
            .filter(|layer| layer.status == LayerStatus::Ready && layer.path.is_some());
        let layer = ready.next()?;
        if ready.next().is_some() {
            return None;
        }
        let clip = [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == layer.clip_id)?;
        if clip.speed != 1.0
            || clip.time_map != vicut_core::ClipTimeMap::default()
            || clip.multicam.is_some()
            || clip.compound.is_some()
        {
            return None;
        }
        Some((layer.path.clone()?, layer.source_ticks, layer.opacity))
    }

    /// True when the open stream still maps 1:1 onto this candidate: same
    /// file and revision, playhead at/after its open tick, source time
    /// advancing by exactly the elapsed playhead time (no cut to another
    /// part of the same file, no retime), and the reader still alive.
    fn stream_is_current(&self, path: &Path, tick: i64, source_tick: i64) -> bool {
        let (Some(state), Some(key)) = (&self.video_stream, &self.video_stream_key) else {
            return false;
        };
        if key.path != path || key.rev != self.rev || tick < key.tick {
            return false;
        }
        if state.lock().map(|s| s.stream.is_finished()).unwrap_or(true) {
            return false;
        }
        let tpf = self.project.fps.ticks_per_frame().max(1);
        let expected = key.source_tick.saturating_add(tick - key.tick);
        (source_tick - expected).abs() <= tpf
    }

    /// True when the monitor is not already showing a frame for (or
    /// within one frame of) the playhead.
    fn preview_needs_frame(&self) -> bool {
        if self.preview_decode_pending {
            return false;
        }
        let tick = self.timeline.playhead_ticks;
        match &self.preview_image {
            Some((image_tick, rev, _)) => {
                *rev != self.rev
                    || (tick - *image_tick).abs() > self.project.fps.ticks_per_frame().max(1)
            }
            None => true,
        }
    }

    /// True when playback is running but no animation-frame pump arrived
    /// for a while (window occluded or frame callbacks throttled). The
    /// background ticker then advances by the real elapsed time so the
    /// playhead never freezes behind the audio clock.
    #[must_use]
    pub fn playback_stalled(&self) -> bool {
        self.playing
            && self
                .last_playback_at
                .map_or(true, |last| last.elapsed() >= Duration::from_millis(120))
    }

    /// Vsync-driven playback pump: advance the playhead by the real time
    /// elapsed since the previous animation frame, keep the audio chunks
    /// fed, and install the next preview frame. Called every frame while
    /// playing so frames land on vsync instead of a drifting fixed timer.
    pub fn playback_advance(&mut self, cx: &mut Context<Self>) {
        if !self.playing {
            self.last_playback_at = None;
            return;
        }
        let now = Instant::now();
        let delta = self
            .last_playback_at
            .replace(now)
            .map_or(Duration::ZERO, |previous| now.duration_since(previous));
        let dt_ticks = (delta.as_secs_f64() * 120_000.0).round() as i64;
        // A/V sync: while audio is flowing, the cpal MasterClock is the
        // authority and the playhead locks to it (sample-exact, so drift
        // stays far under the 8ms gate); wall-clock dt is only the
        // fallback when no audio clock is flowing.
        let step = match self.audio_engine.position_ticks() {
            Some(target)
                if target.as_ticks() >= self.timeline.playhead_ticks
                    && target.as_ticks() <= self.duration_ticks() =>
            {
                target.as_ticks() - self.timeline.playhead_ticks
            }
            _ => dt_ticks,
        };
        self.advance(step);
        if !self.playing {
            // Reached the end: repaint so the transport updates.
            cx.notify();
            return;
        }
        self.after_playhead_move(cx);
        self.pump_playback_frame(cx);
        cx.notify();
    }

    /// Install this tick's preview frame. With one plain video layer the
    /// persistent stream supplies it with an O(1) channel pop on the UI
    /// thread; everything else keeps the coalesced background decode.
    fn pump_playback_frame(&mut self, cx: &mut Context<Self>) {
        let tick = self.timeline.playhead_ticks;
        if let Some((installed, rev, _)) = &self.preview_image
            && *installed == tick
            && *rev == self.rev
        {
            return; // this playhead already has its frame (watchdog + vsync)
        }
        let frame = self.preview_frame();
        let Some((path, source_tick, opacity)) = self.stream_candidate(&frame) else {
            // Gap / multi-layer / retimed playback: no single 1:1 stream.
            self.video_stream = None;
            self.video_stream_key = None;
            if self.preview_needs_frame() {
                self.request_preview_decode(cx);
            }
            return;
        };
        if !self.stream_is_current(&path, tick, source_tick) {
            // Open a stream here; the decode path also fills this tick
            // with one single-frame decode while ffmpeg starts.
            self.video_stream = None;
            self.video_stream_key = None;
            if !self.preview_decode_pending {
                self.request_preview_decode(cx);
            }
            return;
        }
        let (Some(state_arc), Some(key)) =
            (self.video_stream.clone(), self.video_stream_key.clone())
        else {
            return;
        };
        let target = stream_frame_index(key.tick, tick, self.project.fps.ticks_per_frame());
        let mut restart = false;
        let mut stream_error: Option<String> = None;
        let popped = {
            let Ok(mut state) = state_arc.lock() else {
                return;
            };
            if state.next_index > target.saturating_add(1) {
                // Stream position is more than one frame past the playhead
                // (unjournaled backward jump): reopen cleanly.
                restart = true;
                None
            } else if state.next_index == target.saturating_add(1) {
                // Normal case: this tick's frame was already handed out on
                // an earlier pump and the playhead has not crossed into the
                // next frame yet. Hold it — restarting here used to kill
                // and respawn ffmpeg almost every frame, which is the
                // stutter users saw.
                stream_error = state.stream.take_stream_error();
                None
            } else {
                // Drop frames the playhead already passed, bounded so a
                // long stall can never block the UI thread.
                let mut skipped = 0;
                while state.next_index < target && skipped < 12 {
                    if state.stream.try_next_frame().is_none() {
                        break;
                    }
                    state.next_index += 1;
                    skipped += 1;
                }
                let next = if state.next_index == target {
                    state.stream.try_next_frame()
                } else {
                    None
                };
                if next.is_some() {
                    state.next_index += 1;
                } else {
                    // Only consume a stream error when no frame was
                    // handed out this pump, so a failure arriving with
                    // buffered frames surfaces on the next empty pump.
                    stream_error = state.stream.take_stream_error();
                }
                next
            }
        };
        if restart {
            self.video_stream = None;
            self.video_stream_key = None;
            // Start the replacement immediately instead of waiting a tick.
            if !self.preview_decode_pending {
                self.request_preview_decode(cx);
            }
            return;
        }
        if popped.is_none()
            && let Some(error) = stream_error
        {
            // The native reader thread died: surface the cause once,
            // drop the dead stream, and reopen through the single-frame
            // decode path (which names its own engine in any error).
            self.status = format!("Video stream failed: {error}");
            self.video_stream = None;
            self.video_stream_key = None;
            if !self.preview_decode_pending {
                self.request_preview_decode(cx);
            }
            return;
        }
        let Some(decoded) = popped else {
            // Buffer underrun (ffmpeg still starting or slower than real
            // time): hold the previous frame. Spawning a per-frame ffmpeg
            // here is exactly what used to turn a hitch into stutter.
            return;
        };
        let layer_view = frame
            .layers
            .iter()
            .find(|layer| layer.status == LayerStatus::Ready);
        let (reveal, offset, grade) = layer_view.map_or(
            (None, [0.0, 0.0], vicut_core::ColorGrade::default()),
            |layer| (layer.reveal, layer.offset, layer.grade),
        );
        self.install_stream_frame(decoded, tick, opacity, reveal, offset, grade, frame.grade);
    }

    /// Queue one streamed frame for display: opaque full-canvas frames
    /// skip the per-pixel composite entirely; letterboxed/faded/graded
    /// frames blend synchronously (cheap at preview resolution). The
    /// clip grade applies to the raw frame before compositing and the
    /// adjustment grade to the composited canvas, mirroring export.
    fn install_stream_frame(
        &mut self,
        mut decoded: vicut_media::DecodedFrame,
        tick: i64,
        opacity: f32,
        reveal: Option<[f32; 4]>,
        offset: [f32; 2],
        grade: vicut_core::ColorGrade,
        adjustment: vicut_core::ColorGrade,
    ) {
        let media_clip_grade = media_grade(&grade);
        if !media_clip_grade.is_identity() {
            vicut_media::apply_color_grade(&mut decoded, &media_clip_grade);
        }
        let (canvas_w, canvas_h) = self.preview_canvas_size();
        let pass_through = reveal.is_none()
            && offset == [0.0, 0.0]
            && opacity >= 0.999
            && adjustment.is_identity();
        let mut frame = if decoded.width == canvas_w && decoded.height == canvas_h && pass_through {
            decoded
        } else {
            let background = self.preview_background_hex();
            let mut layer = vicut_media::CompositeLayer::new(&decoded, opacity.clamp(0.0, 1.0), 0);
            if let Some(rect) = reveal {
                layer = layer.with_reveal(rect);
            }
            layer = layer.with_offset(offset[0], offset[1]);
            match vicut_media::composite_layers(canvas_w, canvas_h, &background, &[layer]) {
                Ok(composited) => composited,
                Err(err) => {
                    self.status = format!("Preview composite failed: {err}");
                    return;
                }
            }
        };
        if !adjustment.is_identity() {
            vicut_media::apply_color_grade(&mut frame, &media_grade(&adjustment));
        }
        self.preview_canvas_size = (frame.width, frame.height);
        match Self::decoded_to_image(frame) {
            Some(image) => {
                if let Some(old) = self.preview_image.replace((tick, self.rev, image)) {
                    self.prev_frames_to_drop.push(old.2);
                }
                self.preview_error = None;
            }
            None => {
                self.status = "Preview frame had unexpected dimensions.".to_string();
            }
        }
    }

    /// Flat background color behind preview layers (gradients use their
    /// start color; capture/export own the real gradient render).
    fn preview_background_hex(&self) -> String {
        match &self.project.background {
            Some(vicut_core::Background::Color(hex)) => hex.clone(),
            Some(vicut_core::Background::Gradient { from, .. }) => from.clone(),
            None => "000000".to_string(),
        }
    }

    /// Coalesced background decode + composite of every ready layer at the
    /// playhead (each layer served by the shared frame cache when possible).
    /// Never decodes on the UI thread or inside `render()`; stale results
    /// (playhead/`rev` moved meanwhile) are discarded on arrival.
    pub fn request_preview_decode(&mut self, cx: &mut Context<Self>) {
        let Some((tick, rev)) = self.preview_decode_key() else {
            return;
        };
        let frame = self.preview_frame();
        // Single plain layer while playing: open the sequential stream in
        // the background (the playback pump consumes it from the next
        // frame). This async path only ever single-frame decodes, so it
        // can never race the pump for stream frames.
        let stream_candidate = self.stream_candidate(&frame);
        // Never spawn a second decoder for the same playback: a stream that
        // already exists is either current (preview_decode_key returned
        // None) or about to be replaced by the pump after its own seek.
        // Opening a duplicate here used to leave two ffmpeg children
        // fighting for CPU while the preview fell behind — one underrun
        // could snowball into a multi-second stutter cycle.
        let want_open_stream = stream_candidate.is_some() && self.video_stream.is_none();
        let stream_bins = if want_open_stream {
            self.media_binaries().ok()
        } else {
            None
        };
        // Ready layers (bottom→top) cloned whole: the background pass
        // builds engine composite layers from them (transform, grade,
        // mask, chroma, LUT, transition all ride along).
        let layers: Vec<_> = frame
            .layers
            .iter()
            .filter(|layer| layer.status == LayerStatus::Ready)
            .filter(|layer| layer.path.is_some())
            .cloned()
            .collect();
        let adjustment = frame.grade;
        if layers.is_empty() {
            return;
        }
        let (canvas_w, canvas_h) = self.preview_canvas_size();
        let background_hex = self.preview_background_hex();
        let native_enabled = self.settings.native_decode_enabled();
        if self.preview_source.is_none() {
            let hw_accel = self.settings.hw_accel != "off";
            match self.media_binaries() {
                Ok(bins) => {
                    self.preview_source = Some(Arc::new(Mutex::new(
                        AutoFrameSource::new_with_hw_accel(bins, hw_accel, native_enabled),
                    )));
                }
                Err(_) if native_enabled => {
                    // Native-only: Media Foundation needs no FFmpeg binaries.
                    self.preview_source =
                        Some(Arc::new(Mutex::new(AutoFrameSource::native_only(hw_accel))));
                }
                Err(err) => {
                    self.status = format!("Preview unavailable: {err}");
                    return;
                }
            }
        }
        let Some(source) = self.preview_source.clone() else {
            return;
        };
        let cache = Arc::clone(&self.preview_cache);
        self.preview_decode_pending = true;
        let max_w = self.settings.preview_max_width(self.project.width);
        let fps_num = self.project.fps.numerator;
        let fps_den = self.project.fps.denominator;
        let stream_hw_accel = self.settings.hw_accel != "off";
        let gpu_enabled = self.settings.gpu_enabled();
        let scopes_on = self.settings.scopes_enabled;
        let gpu_cell = Arc::clone(&self.gpu_compositor);
        let bg: gpui::Task<
            Result<
                (
                    vicut_media::DecodedFrame,
                    Option<String>,
                    Option<Arc<Mutex<StreamState>>>,
                    String,
                    Option<Arc<vicut_engine_api::Scopes>>,
                ),
                String,
            >,
        > = cx.background_executor().spawn(async move {
            // Open the sequential stream once (handed to the
            // foreground to store for later ticks). When it opens, its
            // first frame IS this tick's preview: no second ffmpeg is
            // spawned to decode the same instant (that duplicate used to
            // fight the stream for CPU at every open).
            let mut opened_stream: Option<Arc<Mutex<StreamState>>> = None;
            let mut stream_first_frame: Option<vicut_media::DecodedFrame> = None;
            if want_open_stream {
                let Some(layer0) = layers.first() else {
                    return Err("no preview layers".to_string());
                };
                let Some(path0) = &layer0.path else {
                    return Err("preview layer has no path".to_string());
                };
                let source_tick0 = layer0.source_ticks;
                // Native Media Foundation first; FFmpeg only as explicit
                // fallback (open_playback_stream chains both reasons; a
                // failure here still falls through to the single-frame
                // AutoFrameSource decode below, which surfaces its error).
                if let Ok(mut stream) = open_playback_stream(
                    stream_bins.as_ref(),
                    path0.as_path(),
                    source_tick0,
                    max_w,
                    fps_num,
                    fps_den,
                    stream_hw_accel,
                    native_enabled,
                ) {
                    // Wait briefly for the first frame (seek + keyframe
                    // decode). On timeout the stream stays open and the
                    // regular single-frame decode below fills this tick.
                    let first = stream.next_frame_timeout(Duration::from_millis(1_200));
                    let next_index = if first.is_some() { 1 } else { 0 };
                    opened_stream = Some(Arc::new(Mutex::new(StreamState { stream, next_index })));
                    stream_first_frame = first;
                }
            }
            let mut decoded_frames: Vec<vicut_media::DecodedFrame> =
                Vec::with_capacity(layers.len());
            // Layers that actually produced a frame, in decode order;
            // zipped with `decoded_frames` when building engine layers.
            let mut served: Vec<&PreviewLayer> = Vec::with_capacity(layers.len());
            let mut errors: Vec<String> = Vec::new();
            for layer in &layers {
                if let Some(frame) = stream_first_frame.take() {
                    // Single-layer stream case: use the stream's own
                    // first frame (already decoded, no extra process).
                    // Colour grading now happens inside the compositor
                    // (layer.grade), never as a CPU pre-pass here.
                    decoded_frames.push(frame);
                    served.push(layer);
                    continue;
                }
                let Some(path) = &layer.path else {
                    continue;
                };
                let source_tick = layer.source_ticks;
                let key = FrameKey::new(path.as_path(), source_tick, max_w);
                let cached = cache
                    .lock()
                    .ok()
                    .and_then(|mut guard| guard.get(&key).cloned());
                let decoded = match cached {
                    Some(hit) => Some(hit),
                    None => {
                        let mut decoder = match source.lock() {
                            Ok(guard) => guard,
                            Err(_) => {
                                errors.push(format!("{}: decoder unavailable", path.display()));
                                continue;
                            }
                        };
                        match FrameSource::frame_at(&mut *decoder, path, source_tick, Some(max_w)) {
                            Ok(frame) => {
                                if let Ok(mut guard) = cache.lock() {
                                    guard.put(key, frame.clone());
                                }
                                Some(frame)
                            }
                            Err(err) => {
                                errors.push(format!("{}: {err}", path.display()));
                                None
                            }
                        }
                    }
                };
                if let Some(frame) = decoded {
                    decoded_frames.push(frame);
                    served.push(layer);
                }
            }
            if decoded_frames.is_empty() {
                let reason = if errors.is_empty() {
                    "no preview layer could be decoded".to_string()
                } else {
                    errors.join("; ")
                };
                return Err(reason);
            }
            let canvas = vicut_engine_api::CanvasSize::new(canvas_w, canvas_h)
                .map_err(|err| err.to_string())?;
            let (bg_r, bg_g, bg_b) = {
                // Project matte is validated at load; malformed hex falls
                // back to black rather than failing the frame.
                let hex = background_hex.strip_prefix('#').unwrap_or(&background_hex);
                let byte = |i: usize| {
                    u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0)
                };
                if hex.len() == 6 {
                    (byte(0), byte(2), byte(4))
                } else {
                    (0, 0, 0)
                }
            };
            let composed: Result<
                (
                    vicut_engine_api::VideoFrame,
                    String,
                    Option<Arc<vicut_engine_api::Scopes>>,
                ),
                String,
            > = (|| -> Result<_, vicut_engine_api::EngineError> {
                let mut bg_bytes = vec![0u8; (canvas_w as usize) * (canvas_h as usize) * 4];
                for px in bg_bytes.chunks_exact_mut(4) {
                    px[0] = bg_b;
                    px[1] = bg_g;
                    px[2] = bg_r;
                    px[3] = 255;
                }
                let bg_frame = vicut_engine_api::VideoFrame::new(
                    canvas_w,
                    canvas_h,
                    vicut_core::MediaTime(0),
                    bg_bytes,
                )?;
                let mut engine_layers = vec![vicut_engine_api::CompositeLayer::new(
                    bg_frame,
                    vicut_core::BlendMode::Normal,
                    1.0,
                )?];
                for (frame, layer) in decoded_frames.iter().zip(&served) {
                    let video = vicut_engine_api::VideoFrame::new(
                        frame.width,
                        frame.height,
                        vicut_core::MediaTime(layer.source_ticks),
                        frame.bgra.clone(),
                    )?;
                    let mut engine_layer =
                        vicut_engine_api::CompositeLayer::new(video, layer.blend, layer.opacity)?;
                    engine_layer = engine_layer.with_transform(layer.transform.clone())?;
                    engine_layer = engine_layer.with_grade(layer.grade)?;
                    if let Some(mask) = &layer.mask {
                        engine_layer = engine_layer.with_mask(mask.clone())?;
                    }
                    if let Some(chroma) = &layer.chroma {
                        engine_layer = engine_layer.with_chroma(chroma.clone())?;
                    }
                    if let Some(lut) = &layer.lut {
                        engine_layer = engine_layer.with_lut(Arc::clone(lut))?;
                    }
                    if let Some(transition) = &layer.transition {
                        engine_layer = engine_layer.with_transition(transition.clone())?;
                    }
                    engine_layers.push(engine_layer);
                }
                let at = vicut_core::MediaTime(0);
                let gpu = gpu_cell.get_or_init(|| {
                    if gpu_enabled {
                        vicut_gpu::WgpuCompositor::new()
                            .map(Arc::new)
                            .map_err(|err| err.to_string())
                    } else {
                        Err("GPU acceleration is off in Settings".to_string())
                    }
                });
                match gpu {
                    Ok(wgpu) if scopes_on => {
                        let (frame, scopes) =
                            wgpu.composite_with_scopes(&engine_layers, canvas, at, &adjustment)?;
                        Ok((
                            frame,
                            format!("wgpu ({})", wgpu.backend_label()),
                            Some(Arc::new(scopes)),
                        ))
                    }
                    Ok(wgpu) => Ok((
                        vicut_engine_api::Compositor::composite_with_adjustment(
                            wgpu.as_ref(),
                            &engine_layers,
                            canvas,
                            at,
                            &adjustment,
                        )?,
                        format!("wgpu ({})", wgpu.backend_label()),
                        None,
                    )),
                    Err(reason) if scopes_on => {
                        let reference = vicut_gpu::ReferenceCompositor;
                        let (frame, scopes) = reference.composite_with_scopes(
                            &engine_layers,
                            canvas,
                            at,
                            &adjustment,
                        )?;
                        Ok((
                            frame,
                            format!("Reference (CPU) — GPU unavailable: {reason}"),
                            Some(Arc::new(scopes)),
                        ))
                    }
                    Err(reason) => {
                        let reference = vicut_gpu::ReferenceCompositor;
                        Ok((
                            vicut_engine_api::Compositor::composite_with_adjustment(
                                &reference,
                                &engine_layers,
                                canvas,
                                at,
                                &adjustment,
                            )?,
                            format!("Reference (CPU) — GPU unavailable: {reason}"),
                            None,
                        ))
                    }
                }
            })()
            .map_err(|err| err.to_string());
            let (video, gpu_label, scopes_out) = composed?;
            let frame = vicut_media::DecodedFrame {
                width: video.width,
                height: video.height,
                bgra: video.bgra,
            };
            let warning = if errors.is_empty() {
                None
            } else {
                Some(format!(
                    "{} layer(s) failed to decode: {}",
                    errors.len(),
                    errors.join("; ")
                ))
            };
            Ok((frame, warning, opened_stream, gpu_label, scopes_out))
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = bg.await;
            weak.update(cx, |editor, cx| {
                editor.preview_decode_pending = false;
                // Display-only: name the decoder serving previews. A
                // contended lock keeps the previous label until the next
                // frame (decode errors themselves surface below).
                if let Some(source) = &editor.preview_source
                    && let Ok(decoder) = source.try_lock()
                {
                    editor.decode_engine_active = decoder.engine_detail();
                }
                if editor.rev == rev {
                    match result {
                        Ok((decoded, warning, new_stream, gpu_label, scopes_out)) => {
                            editor.gpu_engine_active = gpu_label;
                            if let Some(scopes) = scopes_out {
                                let key = Arc::as_ptr(&scopes) as usize;
                                let stale = editor
                                    .scopes_image_cache
                                    .as_ref()
                                    .map(|(known, _)| *known != key)
                                    .unwrap_or(true);
                                editor.scopes = Some(scopes);
                                if stale {
                                    let drawn =
                                        editor.scopes.as_deref().and_then(Self::scopes_to_image);
                                    if let Some(img) = drawn
                                        && let Some(old) =
                                            editor.scopes_image_cache.replace((key, img))
                                    {
                                        editor.prev_frames_to_drop.push(old.1);
                                    }
                                }
                            }
                            if editor.timeline.playhead_ticks == tick || editor.playing {
                                editor.preview_canvas_size = (decoded.width, decoded.height);
                                match Self::decoded_to_image(decoded) {
                                    Some(image) => {
                                        if let Some(old) =
                                            editor.preview_image.replace((tick, rev, image))
                                        {
                                            editor.prev_frames_to_drop.push(old.2);
                                        }
                                        if let Some(warning) = warning {
                                            editor.status = warning;
                                        }
                                    }
                                    None => {
                                        let message =
                                            "decoded frame had unexpected dimensions".to_string();
                                        editor.preview_error = Some((tick, rev, message.clone()));
                                        editor.status = format!("Preview decode failed: {message}");
                                    }
                                }
                                if let Some(new_stream) = new_stream
                                    && let Some((path, source_tick, _)) = &stream_candidate
                                {
                                    editor.video_stream = Some(new_stream);
                                    editor.video_stream_key = Some(StreamKey {
                                        path: path.clone(),
                                        tick,
                                        source_tick: *source_tick,
                                        rev,
                                    });
                                }
                            }
                        }
                        Err(message) => {
                            editor.preview_error = Some((tick, rev, message.clone()));
                            editor.status = format!("Preview decode failed: {message}");
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Start a background MP4 export to `output` (off the UI thread) with
    /// live status updates from a poller task. Refuses when one is running.
    pub fn start_mp4_export(
        &mut self,
        output: &Path,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.export_state.is_some() {
            return Err(
                "MP4 export already in progress — cancel it before starting another.".to_string(),
            );
        }
        self.export_outcome = None;
        let font_file = self.resolved_text_font();
        let spec = crate::render_plan::build_export_spec(
            &self.project,
            &self.assets,
            &font_file,
            self.export_preset,
            output.to_path_buf(),
        )?;
        let bins = self.media_binaries()?;
        let cancel = Arc::new(AtomicBool::new(false));
        let processed = Arc::new(AtomicI64::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let result: Arc<Mutex<Option<Result<(), String>>>> = Arc::new(Mutex::new(None));
        let total_ticks = spec.total_duration_ticks;
        self.export_state = Some(ExportState {
            cancel: Arc::clone(&cancel),
            processed_ticks: Arc::clone(&processed),
            done: Arc::clone(&done),
            result: Arc::clone(&result),
            total_ticks,
            output_path: output.to_path_buf(),
        });
        self.status = format!("Exporting MP4 to {}…", output.display());
        std::thread::spawn(move || {
            let outcome = vicut_media::run_export(&bins, &spec, &cancel, |progress| {
                processed.store(progress.processed_ticks, Ordering::Relaxed);
            });
            let mapped = outcome.map_err(|err| {
                if matches!(err, vicut_media::MediaError::Cancelled) {
                    "cancelled".to_string()
                } else {
                    err.to_string()
                }
            });
            if let Ok(mut slot) = result.lock() {
                *slot = Some(mapped);
            }
            done.store(true, Ordering::Relaxed);
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let snapshot = weak.update(cx, |editor, _cx| {
                    editor.export_state.as_ref().map(|handle| {
                        (
                            handle.done.load(Ordering::Relaxed),
                            handle.processed_ticks.load(Ordering::Relaxed),
                            handle.total_ticks,
                        )
                    })
                });
                let Ok(Some((is_done, processed_ticks, total))) = snapshot else {
                    break;
                };
                if !is_done {
                    weak.update(cx, |editor, cx| {
                        if editor.export_state.is_some() {
                            let pct = if total > 0 {
                                (processed_ticks as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
                            } else {
                                0.0
                            };
                            editor.status = format!("Exporting MP4… {pct:.0}%");
                            cx.notify();
                        }
                    })
                    .ok();
                } else {
                    weak.update(cx, |editor, cx| {
                        if let Some(handle) = editor.export_state.take() {
                            let outcome =
                                handle.result.lock().ok().and_then(|mut slot| slot.take());
                            editor.export_outcome = Some(match &outcome {
                                Some(Ok(())) => Ok(handle.output_path.clone()),
                                Some(Err(message)) => Err(message.clone()),
                                None => Err("unknown error".to_string()),
                            });
                            editor.status = match outcome {
                                Some(Ok(())) => {
                                    format!("Exported MP4 to {}.", handle.output_path.display())
                                }
                                Some(Err(message)) if message == "cancelled" => {
                                    "MP4 export cancelled.".to_string()
                                }
                                Some(Err(message)) => format!("MP4 export failed: {message}"),
                                None => "MP4 export failed: unknown error".to_string(),
                            };
                            cx.notify();
                        }
                    })
                    .ok();
                    break;
                }
            }
        })
        .detach();
        Ok(())
    }

    /// Ask the running MP4 export (if any) to stop; the poller reports the
    /// outcome and clears the export state.
    /// Fraction (0.0..=1.0) of the running MP4 export, for the header
    /// progress label. `None` when no export is running.
    #[must_use]
    pub fn export_progress_fraction(&self) -> Option<f32> {
        self.export_state.as_ref().map(|state| {
            if state.total_ticks > 0 {
                (state.processed_ticks.load(Ordering::Relaxed) as f64 / state.total_ticks as f64)
                    .clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        })
    }

    /// Output path the Export modal shows/uses: the chosen path when set,
    /// otherwise Settings' default export dir (or the project file's
    /// folder) + `<project name>.mp4`.
    pub fn default_export_output_path(&self) -> PathBuf {
        if let Some(path) = &self.export_output_path {
            return path.clone();
        }
        let dir = if self.settings.default_export_dir.trim().is_empty() {
            crate::dialogs::default_dir(self.file_path.as_deref())
        } else {
            PathBuf::from(&self.settings.default_export_dir)
        };
        dir.join(crate::dialogs::suggested_export_name(
            &self.project.name,
            "mp4",
        ))
    }

    pub fn cancel_export(&mut self) {
        if let Some(handle) = &self.export_state {
            handle.cancel.store(true, Ordering::Relaxed);
            self.status = "Cancelling MP4 export…".to_string();
        }
    }

    #[must_use]
    pub fn render_plan(&self) -> RenderPlan {
        build_render_plan(&self.project)
    }

    #[must_use]
    pub fn export_edl(&self) -> String {
        render_plan_to_edl(&self.render_plan())
    }

    #[must_use]
    pub fn export_plan_json(&self) -> String {
        render_plan_to_json(&self.render_plan())
    }

    /// One-line status for the shell bar: file, dirty dot, timecode,
    /// counts, and the last notice.
    #[must_use]
    pub fn status_line(&self) -> String {
        let file = self
            .file_path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("untitled.vicut");
        let dirty = if self.dirty { " ●" } else { "" };
        let timecode = self
            .project
            .fps
            .timecode(MediaTime::from_ticks(self.timeline.playhead_ticks));
        let clips: usize = [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .map(|t| t.clips.len())
            .sum();
        format!(
            "{file}{dirty}  {timecode}  {} clip(s) · {} asset(s)  —  {}",
            clips,
            self.assets.len(),
            self.status
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_ticks_inside_chunk_never_restart_audio() {
        // Buffered chunk [0, 600_000);
        // prefetch zone starts at chunk_end - 240_000 (2s) = 360_000.
        // Normal forward playback ticks must be AudioAction::None so the
        // ticker never re-decodes or bumps the generation mid-playback.
        for playhead in [0, 1_200, 30_000, 120_000, 359_999] {
            assert_eq!(
                audio_action(playhead, 0, 600_000, false, false),
                AudioAction::None,
                "forward tick at {playhead} must not restart audio"
            );
        }
        // Near the end: prefetch exactly once, then quiet while pending.
        assert_eq!(
            audio_action(360_000, 0, 600_000, false, false),
            AudioAction::PrefetchNext
        );
        assert_eq!(
            audio_action(599_999, 0, 600_000, false, true),
            AudioAction::None,
            "no second prefetch while one is in flight"
        );
        // Outside the chunk (seek/edit/loop wrap): fresh chunk, unless a
        // decode is already in flight (no storm).
        assert_eq!(
            audio_action(600_000, 0, 600_000, false, false),
            AudioAction::StartChunk
        );
        assert_eq!(
            audio_action(700_000, 0, 600_000, false, false),
            AudioAction::StartChunk
        );
        assert_eq!(
            audio_action(700_000, 0, 600_000, true, false),
            AudioAction::None,
            "in-flight decode coalesces ticker calls"
        );
        // Nothing buffered yet (MIN window): always start.
        assert_eq!(
            audio_action(0, i64::MIN, i64::MIN, false, false),
            AudioAction::StartChunk
        );
    }

    fn needed_source_range_scales_by_speed_and_window() {
        use std::path::PathBuf as P;
        let seg = AudioMixSegment {
            path: P::from("clip.mp4"),
            timeline_start_ticks: 120_000, // 1s in
            duration_ticks: 240_000,       // 2s long
            source_in_ticks: 60_000,       // starts 0.5s into the file
            speed: 2.0,
            volume: 1.0,
            fade_in_ticks: 0,
            fade_out_ticks: 0,
        };
        // Window [1s, 2s): reads source [60_000, 60_000 + 1s*2) = [60k, 300k).
        let (start, end) =
            needed_source_range(&[seg.clone()], &P::from("clip.mp4"), 120_000, 240_000);
        assert_eq!((start, end), (60_000, 300_000));
        // Window entirely after the segment: empty range at window start.
        let (start, end) = needed_source_range(&[seg], &P::from("clip.mp4"), 600_000, 720_000);
        assert_eq!(start, end);
    }

    fn collect_audio_respects_mute_solo_and_missing() {
        let mut editor = EditorState::with_demo();
        let dir = std::env::temp_dir();
        let path_a = dir.join("vicut_audio_test_a.mp4");
        let path_b = dir.join("vicut_audio_test_b.mp4");
        std::fs::write(&path_a, [0u8; 16]).unwrap();
        std::fs::write(&path_b, [0u8; 16]).unwrap();
        let (assets, failures) = editor.import_paths(&[path_a.clone(), path_b.clone()]);
        assert!(failures.is_empty());
        assert_eq!(assets.len(), 2);
        editor.add_clip_for_asset(&assets[0].id).expect("place a");
        editor.add_clip_for_asset(&assets[1].id).expect("place b");

        // Both clips audible initially.
        let segments = editor.collect_audio_segments();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].path, path_a);
        assert_eq!(segments[0].timeline_start_ticks, 0);
        assert_eq!(segments[0].volume, 1.0);

        // A missing asset is skipped (clips keep a Missing link).
        editor.assets[1].missing = true;
        let segments = editor.collect_audio_segments();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].path, path_a);

        // A muted track contributes nothing.
        editor.project.tracks.main.muted = true;
        assert!(editor.collect_audio_segments().is_empty());
        editor.project.tracks.main.muted = false;
        assert_eq!(editor.collect_audio_segments().len(), 1);

        // A soloed (empty) audio lane silences non-solo tracks.
        editor.add_audio_track().expect("add audio track");
        editor.project.tracks.audio[0].solo = true;
        assert!(editor.collect_audio_segments().is_empty());
        editor.project.tracks.audio[0].solo = false;
        assert_eq!(editor.collect_audio_segments().len(), 1);
    }

    fn editor_with_clip() -> EditorState {
        let mut editor = EditorState::with_demo();
        let dir = std::env::temp_dir();
        let path = dir.join("vicut_editor_test.mp4");
        std::fs::write(&path, [0u8; 16]).unwrap();
        let (assets, failures) = editor.import_paths(&[path]);
        assert!(failures.is_empty());
        assert_eq!(assets.len(), 1);
        editor.add_clip_for_asset(&assets[0].id).expect("place");
        editor
    }

    #[test]
    fn place_split_undo_redo() {
        let mut editor = editor_with_clip();
        let clip_id = editor.timeline.selection[0].clone();
        let track_id = editor.project.tracks.main.id.clone();
        editor
            .split_clip_at(&track_id, &clip_id, 300_000)
            .expect("split");
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
        assert!(editor.can_undo());
        assert!(editor.undo());
        assert_eq!(editor.project.tracks.main.clips.len(), 1);
        assert!(editor.can_redo());
        assert!(editor.redo());
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
    }

    #[test]
    fn relink_clears_missing_and_updates_path() {
        let mut editor = EditorState::with_demo();
        let dir = std::env::temp_dir();
        let target = dir.join("vicut_relink_target.mp4");
        std::fs::write(&target, [0u8; 16]).unwrap();
        editor.assets.push(crate::media::DesktopAsset {
            id: "asset_x".to_string(),
            name: "gone.mp4".to_string(),
            kind: crate::media::MediaKind::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 0,
            path: dir.join("vicut_gone.mp4"),
            duration_ticks: 120_000,
            width: None,
            height: None,
            fps_num: None,
            fps_den: None,
            has_video: false,
            has_audio: false,
            thumbnail: None,
            waveform: None,
            missing: true,
        });
        editor
            .relink_asset("asset_x", target.clone())
            .expect("relink");
        let asset = &editor.assets[0];
        assert!(!asset.missing, "relinked asset is present");
        assert_eq!(asset.path, target);
        assert_eq!(asset.size_bytes, 16);
        assert_eq!(asset.duration_ticks, 0, "probe state resets for hydration");
        assert!(editor.relink_asset("nope", target.clone()).is_err());
        std::fs::remove_file(&target).ok();
    }

    #[test]
    fn track_add_remove_and_undo() {
        let mut editor = EditorState::with_demo();
        let main_id = editor.project.tracks.main.id.clone();
        assert!(editor.remove_track(&main_id).is_err(), "main track refuses");

        let id = editor.add_overlay_track().expect("add video track");
        assert_eq!(editor.project.tracks.overlay.len(), 1);
        assert_eq!(editor.project.tracks.overlay[0].id, id);

        editor.remove_track(&id).expect("remove video track");
        assert!(editor.project.tracks.overlay.is_empty());

        assert!(editor.undo(), "removal is undoable");
        assert_eq!(editor.project.tracks.overlay.len(), 1);
        assert!(editor.undo(), "addition is undoable");
        assert!(editor.project.tracks.overlay.is_empty());

        let audio_id = editor.add_audio_track().expect("add audio track");
        assert_eq!(editor.project.tracks.audio.len(), 1);
        assert_eq!(editor.project.tracks.audio[0].id, audio_id);
    }

    #[test]
    fn undo_to_saved_state_clears_dirty() {
        let mut editor = EditorState::with_demo();
        assert!(!editor.dirty, "fresh demo starts clean");
        editor.add_overlay_track().expect("edit");
        assert!(editor.dirty, "edit marks dirty");
        assert!(editor.undo());
        assert!(!editor.dirty, "undo back to the saved state clears dirty");
        assert!(editor.redo());
        assert!(editor.dirty, "redo away from the saved state re-dirties");
    }

    #[test]
    fn inspector_edits_clamp_and_respect_locks() {
        let mut editor = editor_with_clip();
        let clip_id = editor.timeline.selection[0].clone();
        let track_id = editor.project.tracks.main.id.clone();

        editor
            .set_clip_speed(&track_id, &clip_id, 500.0)
            .expect("speed clamps to core max");
        assert_eq!(editor.project.tracks.main.clips[0].speed, 100.0);

        editor
            .set_clip_volume(&track_id, &clip_id, -1.0)
            .expect("volume clamps to zero");
        assert_eq!(editor.project.tracks.main.clips[0].volume, 0.0);

        editor
            .set_clip_fades(&track_id, &clip_id, 99_000_000, -5)
            .expect("fades clamp to duration");
        let clip = &editor.project.tracks.main.clips[0];
        assert_eq!(clip.fade_in.as_ticks(), clip.duration.as_ticks());
        assert_eq!(clip.fade_out.as_ticks(), 0);

        // Locked track: refused, previous value untouched.
        editor
            .set_track_flags(&track_id, None, Some(true), None, None)
            .expect("lock track");
        assert!(editor.set_clip_speed(&track_id, &clip_id, 1.0).is_err());
        assert_eq!(editor.project.tracks.main.clips[0].speed, 100.0);
    }

    #[test]
    fn failed_op_is_not_journaled() {
        let mut editor = editor_with_clip();
        let history_len = editor.past.len();
        let track_id = editor.project.tracks.main.id.clone();
        // Splitting outside the clip must fail AND leave history untouched.
        assert!(editor.split_clip_at(&track_id, "clip_999", 10).is_err());
        assert_eq!(editor.past.len(), history_len);
    }

    #[test]
    fn failed_edit_preserves_redo_history() {
        let mut editor = editor_with_clip();
        let clip_id = editor.timeline.selection[0].clone();
        let track_id = editor.project.tracks.main.id.clone();
        editor
            .split_clip_at(&track_id, &clip_id, 300_000)
            .expect("split");
        assert!(editor.undo());
        assert!(editor.can_redo());
        let future_len = editor.future.len();
        // A failing edit (trimming to a zero-length clip) must restore the
        // redo stack its checkpoint cleared, not wipe it.
        assert!(editor.trim_clip_end(&track_id, &clip_id, 0).is_err());
        assert_eq!(editor.future.len(), future_len);
        assert!(editor.can_redo());
        assert!(editor.redo());
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
    }

    #[test]
    fn open_save_round_trip() {
        let editor = editor_with_clip();
        let json = editor.to_json();
        let mut reopened = EditorState::with_demo();
        reopened.open_json(&json, None).expect("reopens");
        assert_eq!(reopened.project, editor.project);
        assert_eq!(reopened.duration_ticks(), editor.duration_ticks());
    }

    #[test]
    fn save_replaces_atomically_and_preserves_original_on_invalid() {
        let mut editor = editor_with_clip();
        let dir = std::env::temp_dir().join(format!("vicut_save_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("project.vicut");
        std::fs::write(&path, "ORIGINAL").unwrap();

        // Valid project: save replaces the file and clears dirty.
        editor.dirty = true;
        editor.save_file(&path).expect("save");
        assert!(!editor.dirty);
        assert_ne!(std::fs::read_to_string(&path).unwrap(), "ORIGINAL");

        // Invalid project: save is refused and the file is untouched.
        editor.project.tracks.main.clips[0].name = "  ".to_string();
        editor.dirty = true;
        let err = editor.save_file(&path).unwrap_err();
        assert!(err.contains("invalid project"), "unexpected error: {err}");
        assert!(editor.dirty);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transport_stops_at_end() {
        let mut editor = editor_with_clip();
        editor.seek_to_start();
        editor.toggle_play();
        assert!(editor.playing);
        editor.advance(editor.duration_ticks() + 1);
        assert!(!editor.playing);
        assert_eq!(editor.timeline.playhead_ticks, editor.duration_ticks());
    }

    #[test]
    fn preview_and_export_agree() {
        let editor = editor_with_clip();
        let frame = editor.preview_frame();
        assert_eq!(frame.layers.len(), 1);
        let plan = editor.render_plan();
        assert_eq!(plan.segments.len(), 1);
        assert_eq!(plan.segments[0].asset_id, frame.layers[0].asset_id);
        assert!(editor.export_edl().starts_with("# VICUT EDL v4"));
    }

    #[test]
    fn stream_frame_index_maps_playhead_time_to_frames() {
        assert_eq!(stream_frame_index(10_000, 10_000, 4_000), 0);
        assert_eq!(stream_frame_index(10_000, 14_000, 4_000), 1);
        assert_eq!(stream_frame_index(10_000, 26_000, 4_000), 4);
        assert_eq!(stream_frame_index(0, 4_004, 4_004), 1);
        // Playhead before the open tick never maps backwards.
        assert_eq!(stream_frame_index(10_000, 0, 4_000), 0);
    }
}
