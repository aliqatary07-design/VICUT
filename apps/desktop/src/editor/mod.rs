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
use crate::render_plan::{build_render_plan, render_plan_to_edl, render_plan_to_json};
use crate::settings::AppSettings;
use crate::timeline_state::{TimelineState, project_duration_ticks};
use vicut_core::render_plan::RenderPlan;

mod drag_scrub;
mod effects_ops;
mod export_ops;
mod playback;
mod preview_ops;
mod settings_ops;
mod text_editing;
mod timeline_ops;

pub(crate) use drag_scrub::{GizmoMode, PaneKind, ScrubTarget, TransformField};
pub(crate) use export_ops::ExportState;
pub use text_editing::TextPresetKind;
pub(crate) use text_editing::TextSubmitTarget;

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

/// Right-click context menu target (rendered by the shell overlay).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContextMenu {
    Clip { track: String, clip: String },
    Track { track: String },
    Preview,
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
    /// Real-time integrated loudness (LUFS) updated as playback chunks mix.
    pub audio_lufs: Option<f32>,
    /// Running K-weighted loudness meter reset on stop/seek.
    pub lufs_meter: vicut_audio::dsp::LufsMeter,
    /// Master 3-band EQ gains `[low, mid, high]` in dB (`-12.0..=12.0`).
    pub master_eq_gains: [f32; 3],
    /// Master compressor toggle.
    pub master_comp_enabled: bool,
    /// Master noise gate toggle.
    pub master_gate_enabled: bool,
    /// Real-time 3-band biquad EQ applied to mixed playback audio.
    pub master_eq: vicut_audio::dsp::ThreeBandEq,
    /// Real-time compressor/gate applied to mixed playback audio.
    pub master_dynamics: vicut_audio::dsp::DynamicsProcessor,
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
    /// Snapshot at the last save/open. `dirty` is recomputed
    /// against it on undo/redo, so returning to the saved state clears the
    /// unsaved dot instead of leaving it stuck on.
    saved_snapshot: Option<(Project, DocExtras)>,
    /// Whether crash-recovery and user-profile persistence are active
    /// (disabled in isolated unit-test sessions).
    persist_user_state: bool,
    past: Vec<(Project, DocExtras)>,
    future: Vec<(Project, DocExtras)>,
    id_counter: u64,
    /// Playback diagnostics counters (Settings, Engine tab): stream
    /// frames received, frames skipped by the catch-up drop loop,
    /// buffer-underrun holds, and video-stream reopenings.
    diag_frames_presented: u64,
    diag_frames_skipped: u64,
    diag_buffer_underruns: u64,
    diag_stream_restarts: u64,
}

impl EditorState {
    /// Fresh demo document (same shape as the old shell stub, now editable).
    #[must_use]
    pub fn with_demo(cx: &mut Context<Self>) -> Self {
        Self::build_initial(cx, AppSettings::load(), true)
    }

    /// Isolated demo document for unit tests: uses default settings and never
    /// reads or writes `%APPDATA%/VICUT/recovery.json` or `settings.json`.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_clean_demo(cx: &mut Context<Self>) -> Self {
        Self::build_initial(cx, AppSettings::default(), false)
    }

    fn build_initial(
        cx: &mut Context<Self>,
        settings: AppSettings,
        persist_user_state: bool,
    ) -> Self {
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
        let mut recovered = false;
        let mut extras = DocExtras::default();
        let mut assets: Vec<DesktopAsset> = Vec::new();
        let mut project = project;
        if persist_user_state {
            let recovery_path = AppSettings::settings_path()
                .parent()
                .map(|parent| parent.join("recovery.json"))
                .unwrap_or_else(|| PathBuf::from("recovery.json"));
            if let Ok(text) = std::fs::read_to_string(&recovery_path)
                && let Ok(loaded) = project_file::load_json(&text)
            {
                project = loaded.project;
                extras = loaded.extras;
                assets = loaded.assets;
                recovered = true;
            }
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
            audio_lufs: None,
            lufs_meter: vicut_audio::dsp::LufsMeter::new(48_000.0),
            master_eq_gains: [0.0, 0.0, 0.0],
            master_comp_enabled: false,
            master_gate_enabled: false,
            master_eq: vicut_audio::dsp::ThreeBandEq::new(48_000.0),
            master_dynamics: vicut_audio::dsp::DynamicsProcessor::new(
                48_000.0,
                vicut_audio::dsp::DynamicsParams::default(),
            ),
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
            persist_user_state,
            past: Vec::new(),
            future: Vec::new(),
            id_counter: 1,
            diag_frames_presented: 0,
            diag_frames_skipped: 0,
            diag_buffer_underruns: 0,
            diag_stream_restarts: 0,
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

    /// Set master 3-band EQ gains `[low, mid, high]` in dB and update the live DSP filter.
    pub fn set_master_eq_gains(&mut self, gains: [f32; 3]) {
        self.master_eq_gains = [
            gains[0].clamp(-12.0, 12.0),
            gains[1].clamp(-12.0, 12.0),
            gains[2].clamp(-12.0, 12.0),
        ];
        self.master_eq.set_gains(
            self.master_eq_gains[0],
            self.master_eq_gains[1],
            self.master_eq_gains[2],
        );
    }

    /// Toggle master compressor or noise gate and rebuild the live dynamics processor.
    pub fn toggle_master_dynamics(&mut self, comp: bool, gate: bool) {
        self.master_comp_enabled = comp;
        self.master_gate_enabled = gate;
        self.master_dynamics = vicut_audio::dsp::DynamicsProcessor::new(
            48_000.0,
            vicut_audio::dsp::DynamicsParams {
                comp_enabled: self.master_comp_enabled,
                gate_enabled: self.master_gate_enabled,
                ..Default::default()
            },
        );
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
        self.file_path = path.clone();
        self.dirty = false;
        self.clear_recovery_journal();
        if self.persist_user_state
            && let Some(opened_path) = path.as_deref()
        {
            self.settings
                .record_recent_project(opened_path, &self.project.name);
            let _ = self.settings.save();
        }
        self.status = format!("Opened {}.", self.project.name);
        Ok(())
    }

    pub fn load_file(&mut self, path: &Path) -> Result<(), String> {
        let text = crate::dialogs::read_text_file(path)?;
        self.open_json(&text, Some(path.to_path_buf()))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Start a fresh untitled project in this session (Home → New Project).
    ///
    /// The caller guards unsaved work first: this replaces the document
    /// without a prompt, exactly like [`Self::open_json`]. The media bin,
    /// timeline view, history, and preview caches reset; engine handles,
    /// settings, and the audio device survive. The crash-recovery journal of
    /// the abandoned document is cleared only because callers never invoke
    /// this while `dirty` (the journal is written only for dirty documents).
    pub fn new_project(&mut self) {
        let (width, height) = self.settings.default_dimensions();
        let (fps_num, fps_den) = self.settings.default_frame_rate();
        let project = Project::new(
            "untitled-project",
            "Untitled project",
            width,
            height,
            FrameRate::new(fps_num, fps_den),
            "main-track",
        )
        .expect("default project constants are valid");
        self.stop();
        self.project = project;
        self.extras = DocExtras::default();
        self.assets.clear();
        self.timeline = TimelineState::default();
        if let Some(old) = self.preview_image.take() {
            self.prev_frames_to_drop.push(old.2);
        }
        self.preview_decode_pending = false;
        self.preview_error = None;
        self.past.clear();
        self.future.clear();
        self.file_path = None;
        self.dirty = false;
        self.saved_snapshot = Some((self.project.clone(), self.extras.clone()));
        self.text_input_focused = false;
        self.show_palette = false;
        self.palette_input_focused = false;
        self.context_menu = None;
        self.bump_rev();
        self.clear_recovery_journal();
        self.status = "New project.".to_string();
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
        if self.persist_user_state {
            self.settings
                .record_recent_project(path, &self.project.name);
            let _ = self.settings.save();
        }
        self.status = format!("Saved {}.", path.display());
        Ok(())
    }

    pub fn remove_recent_project(&mut self, path: &Path) {
        if self.settings.remove_recent_project(path) && self.persist_user_state {
            let _ = self.settings.save();
        }
    }

    /// Live cache diagnostics: `(preview_mb, preview_frames, audio_clips)`.
    pub fn cache_diagnostics(&self) -> (usize, usize, usize) {
        let (frame_mb, frame_count) = self
            .preview_cache
            .lock()
            .map(|c| (c.used_bytes() / 1024 / 1024, c.len()))
            .unwrap_or((0, 0));
        let audio_chunks = self.audio_cache.lock().map(|c| c.len()).unwrap_or(0);
        (frame_mb, frame_count, audio_chunks)
    }

    /// Playback-stream counters for the Settings, Engine tab readout:
    /// `(frames in, frames skipped, underrun holds, stream restarts)`.
    #[must_use]
    pub fn playback_diagnostics(&self) -> (u64, u64, u64, u64) {
        (
            self.diag_frames_presented,
            self.diag_frames_skipped,
            self.diag_buffer_underruns,
            self.diag_stream_restarts,
        )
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

    #[must_use]
    pub fn asset(&self, asset_id: &str) -> Option<&DesktopAsset> {
        self.assets.iter().find(|a| a.id == asset_id)
    }

    // -- timeline edits (each is one journal entry) ----------------------------

    fn validation_message(err: ValidationError) -> String {
        err.to_string()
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
mod tests;
