//! Seekable frame decoding for the preview monitor.
//!
//! Phase 1 is **native-first**: [`AutoFrameSource`] tries the in-process
//! Media Foundation decoder ([`crate::mf_video`]) per path and latches
//! to the child-process `ffmpeg` decoder
//! (`ffmpeg -ss <t> -i <file> -frames:v 1 -vf scale=…,format=bgra
//! -f rawvideo pipe:1`) only on an explicit native failure — the active
//! engine is always visible via [`AutoFrameSource::engine_detail`].
//! [`FrameSource`] remains the caller-facing seam. [`FrameCache`] bounds
//! frames by count; [`BoundedFrameCache`] bounds them by bytes
//! (settings `cache_mb` → bytes) so scrubbing stays inside the user's
//! cache budget.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use vicut_core::MediaTime;
use vicut_engine_api::VideoDecoder;

use crate::mf_video::{MediaFoundationDecoder, MfOptions, MfVideoStream};

use crate::error::MediaError;
use crate::probe::{MediaInfo, probe_media};
use crate::process::{MediaBinaries, os_args, push_path};
use crate::ticks_to_seconds;

/// One decoded video frame, tightly packed rows of BGRA8 pixels
/// (`width * height * 4` bytes) — the layout GPUI's `RenderImage` wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl DecodedFrame {
    pub fn expected_bytes(width: u32, height: u32) -> Option<usize> {
        (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
    }

    pub fn byte_len(&self) -> usize {
        self.bgra.len()
    }
}

/// Source of decoded frames at project ticks. Implementations may be
/// stateful (a decode worker) — hence `&mut self`.
pub trait FrameSource {
    /// Decode the frame shown at `tick`, optionally downscaled so its
    /// width does not exceed `max_width` (aspect ratio preserved).
    fn frame_at(
        &mut self,
        path: &Path,
        tick: i64,
        max_width: Option<u32>,
    ) -> Result<DecodedFrame, MediaError>;
}

/// `ffmpeg` child-process [`FrameSource`]. Probe results are cached per
/// path so repeated seeks do not re-probe.
#[derive(Debug, Clone)]
pub struct FfmpegFrameSource {
    binaries: MediaBinaries,
    probe_cache: HashMap<PathBuf, MediaInfo>,
    hw_accel: bool,
}

impl FfmpegFrameSource {
    pub fn new(binaries: MediaBinaries) -> Self {
        FfmpegFrameSource {
            binaries,
            probe_cache: HashMap::new(),
            hw_accel: false,
        }
    }

    /// Source honoring the Settings hw-accel preference
    /// (`-hwaccel auto` when enabled, software decode otherwise).
    pub fn new_with_hw_accel(binaries: MediaBinaries, hw_accel: bool) -> Self {
        FfmpegFrameSource {
            binaries,
            probe_cache: HashMap::new(),
            hw_accel,
        }
    }

    fn info_for(&mut self, path: &Path) -> Result<MediaInfo, MediaError> {
        if let Some(info) = self.probe_cache.get(path) {
            return Ok(info.clone());
        }
        let info = probe_media(&self.binaries, path)?;
        self.probe_cache.insert(path.to_path_buf(), info.clone());
        Ok(info)
    }
}

impl FrameSource for FfmpegFrameSource {
    fn frame_at(
        &mut self,
        path: &Path,
        tick: i64,
        max_width: Option<u32>,
    ) -> Result<DecodedFrame, MediaError> {
        let info = self.info_for(path)?;
        decode_frame_with_info(&self.binaries, path, &info, tick, max_width, self.hw_accel)
    }
}

/// One-shot decode without a probe cache (probes internally).
pub fn decode_frame(
    binaries: &MediaBinaries,
    path: &Path,
    tick: i64,
    max_width: Option<u32>,
) -> Result<DecodedFrame, MediaError> {
    let info = probe_media(binaries, path)?;
    decode_frame_with_info(binaries, path, &info, tick, max_width, false)
}

fn decode_frame_with_info(
    binaries: &MediaBinaries,
    path: &Path,
    info: &MediaInfo,
    tick: i64,
    max_width: Option<u32>,
    hw_accel: bool,
) -> Result<DecodedFrame, MediaError> {
    let tick = tick.max(0);
    let fail = |reason: String| MediaError::Decode {
        path: path.to_path_buf(),
        tick,
        reason,
    };
    if !info.has_video {
        return Err(fail("media has no video stream".to_string()));
    }
    if info.width == 0 || info.height == 0 {
        return Err(fail("could not determine video dimensions".to_string()));
    }
    let (w, h) = scaled_dims(info.width, info.height, max_width);
    let expected = DecodedFrame::expected_bytes(w, h)
        .ok_or_else(|| fail(format!("frame dimensions {w}x{h} overflow usize")))?;

    let seconds = format!("{:.6}", ticks_to_seconds(tick));
    let filter = format!("scale={w}:{h},format=bgra");
    let mut args = os_args(&["-nostdin", "-v", "error"]);
    if hw_accel {
        args.extend(os_args(&["-hwaccel", "auto"]));
    }
    args.extend(os_args(&["-ss", &seconds, "-i"]));
    push_path(&mut args, path);
    args.extend(os_args(&[
        "-frames:v",
        "1",
        "-vf",
        &filter,
        "-f",
        "rawvideo",
        "pipe:1",
    ]));
    let bytes = binaries.ffmpeg_stdout(&args)?;
    if bytes.len() != expected {
        return Err(fail(format!(
            "expected {expected} bytes of raw BGRA for a {w}x{h} frame, got {} \
             (timestamp may be past the end of the stream)",
            bytes.len()
        )));
    }
    Ok(DecodedFrame {
        width: w,
        height: h,
        bgra: bytes,
    })
}

/// Configuration for a persistent sequential playback stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoStreamConfig {
    /// Downscale width cap (aspect preserved, never upscales).
    pub max_width: u32,
    /// Project frame-rate numerator (fps filter rate).
    pub fps_num: u32,
    /// Project frame-rate denominator.
    pub fps_den: u32,
    /// `-hwaccel auto` when true, software decode when false.
    pub hw_accel: bool,
}

/// Maximum frames buffered ahead of the playhead (ring buffer depth).
/// 16 frames ≈ 20–30 MB at 720p preview sizes; OS pipe backpressure
/// naturally pauses ffmpeg when the buffer is full.
pub const VIDEO_STREAM_BUFFER_FRAMES: usize = 16;

/// RAII guard: killing + reaping the ffmpeg child on drop (pause, seek,
/// edit, app exit) so no orphan `ffmpeg.exe` processes survive.
struct StreamChildGuard(std::process::Child);

impl Drop for StreamChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Persistent sequential BGRA decoder for smooth playback: ONE ffmpeg
/// child decodes frame-after-frame into a bounded channel from a reader
/// thread, instead of a fresh subprocess per frame. Frames are handed
/// out in order via [`Self::try_next_frame`]; dropping the stream kills
/// the child and joins both threads without deadlocking.
pub struct VideoPlaybackStream {
    _guard: StreamChildGuard,
    rx: Option<std::sync::mpsc::Receiver<DecodedFrame>>,
    reader_thread: Option<std::thread::JoinHandle<()>>,
    stderr_thread: Option<std::thread::JoinHandle<()>>,
    finished: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub width: u32,
    pub height: u32,
    frames_read: u64,
}

impl VideoPlaybackStream {
    /// Open a stream decoding sequentially from `start_tick`, scaled to
    /// `config.max_width` (even dimensions) and resampled to the project
    /// frame rate. `info` comes from a prior probe.
    pub fn open_with_info(
        binaries: &MediaBinaries,
        path: &Path,
        info: &MediaInfo,
        start_tick: i64,
        config: VideoStreamConfig,
    ) -> Result<Self, MediaError> {
        let decode_err = |reason: String| MediaError::Decode {
            path: path.to_path_buf(),
            tick: start_tick,
            reason,
        };
        if !info.has_video {
            return Err(decode_err("media has no video stream".to_string()));
        }
        if info.width == 0 || info.height == 0 {
            return Err(decode_err(
                "could not determine video dimensions".to_string(),
            ));
        }
        let (mut w, mut h) = scaled_dims(info.width, info.height, Some(config.max_width));
        if w % 2 == 1 {
            w = w.saturating_sub(1).max(2);
        }
        if h % 2 == 1 {
            h = h.saturating_sub(1).max(2);
        }
        let frame_bytes = DecodedFrame::expected_bytes(w, h)
            .ok_or_else(|| decode_err(format!("frame dimensions {w}x{h} overflow usize")))?;
        let start_sec = format!("{:.6}", ticks_to_seconds(start_tick.max(0)));
        let fps = format!("{}/{}", config.fps_num.max(1), config.fps_den.max(1));
        let filter = format!("scale={w}:{h}:flags=fast_bilinear,fps={fps}");
        let mut args = os_args(&["-nostdin", "-hide_banner", "-v", "error"]);
        if config.hw_accel {
            args.extend(os_args(&["-hwaccel", "auto"]));
        }
        args.extend(os_args(&["-ss", &start_sec, "-i"]));
        push_path(&mut args, path);
        // Video-only output: never decode audio/subtitles/data into the
        // playback pipe (needless CPU that competes with the frame path).
        args.extend(os_args(&[
            "-map", "0:v:0", "-an", "-sn", "-dn", "-vf", &filter, "-pix_fmt", "bgra", "-f",
            "rawvideo", "pipe:1",
        ]));

        let mut cmd = std::process::Command::new(&binaries.ffmpeg);
        cmd.args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|source| MediaError::Spawn {
            tool: "ffmpeg",
            path: binaries.ffmpeg.clone(),
            source,
        })?;
        let other_io = |what: &str| {
            MediaError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                format!("ffmpeg {what} was not piped"),
            ))
        };
        let mut stdout = child.stdout.take().ok_or_else(|| other_io("stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| other_io("stderr"))?;

        let (tx, rx) = std::sync::mpsc::sync_channel::<DecodedFrame>(VIDEO_STREAM_BUFFER_FRAMES);
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader_finished = finished.clone();
        let reader_thread = std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = vec![0u8; frame_bytes];
            loop {
                match stdout.read_exact(&mut buf) {
                    Ok(()) => {
                        let taken = std::mem::replace(&mut buf, vec![0u8; frame_bytes]);
                        let frame = DecodedFrame {
                            width: w,
                            height: h,
                            bgra: taken,
                        };
                        if tx.send(frame).is_err() {
                            break; // receiver dropped (stream closed)
                        }
                    }
                    Err(_) => break, // EOF or child killed
                }
            }
            reader_finished.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let stderr_thread = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    // Drained and discarded: keeps the pipe moving so
                    // ffmpeg can never stall on a full stderr buffer.
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        });

        Ok(VideoPlaybackStream {
            _guard: StreamChildGuard(child),
            rx: Some(rx),
            reader_thread: Some(reader_thread),
            stderr_thread: Some(stderr_thread),
            finished,
            width: w,
            height: h,
            frames_read: 0,
        })
    }

    /// Non-blocking pop of the next sequential frame. `None` when the
    /// ring buffer is momentarily empty (ffmpeg still catching up) or
    /// the stream has ended — callers fall back to single-frame decode.
    pub fn try_next_frame(&mut self) -> Option<DecodedFrame> {
        let rx = self.rx.as_ref()?;
        match rx.try_recv() {
            Ok(frame) => {
                self.frames_read += 1;
                Some(frame)
            }
            Err(_) => None,
        }
    }

    /// Blocking pop with a deadline (tests / first-frame waits).
    pub fn next_frame_timeout(&mut self, timeout: std::time::Duration) -> Option<DecodedFrame> {
        let rx = self.rx.as_ref()?;
        match rx.recv_timeout(timeout) {
            Ok(frame) => {
                self.frames_read += 1;
                Some(frame)
            }
            Err(_) => None,
        }
    }

    /// Frames handed out so far (monotonic within a stream).
    pub fn frames_read(&self) -> u64 {
        self.frames_read
    }

    /// True once the reader thread reached EOF (end of stream reached
    /// or the child was stopped).
    pub fn is_finished(&self) -> bool {
        self.finished.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for VideoPlaybackStream {
    fn drop(&mut self) {
        // Close the channel first so a reader blocked on send unblocks,
        // then kill the child so a reader blocked on read hits EOF;
        // both threads then exit and join without deadlocking. The
        // guard's own Drop reaps the child (kill/wait are no-ops once
        // it has exited).
        self.rx.take();
        let _ = self._guard.0.kill();
        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.stderr_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Downscale dimensions preserving aspect ratio; never upscales.
pub(crate) fn scaled_dims(width: u32, height: u32, max_width: Option<u32>) -> (u32, u32) {
    match max_width {
        None => (width, height),
        Some(max_w) if max_w >= width || max_w == 0 => (width, height),
        Some(max_w) => {
            let h = ((height as u64 * max_w as u64) / width as u64).max(1);
            (max_w, h as u32)
        }
    }
}

// ---------------------------------------------------------------------------
// Frame cache (bounded LRU)
// ---------------------------------------------------------------------------

/// Identity of a cached frame: file + timestamp + decode width.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FrameKey {
    pub path: PathBuf,
    pub tick: i64,
    pub width: u32,
}

impl FrameKey {
    pub fn new(path: &Path, tick: i64, width: u32) -> Self {
        FrameKey {
            path: path.to_path_buf(),
            tick,
            width,
        }
    }
}

/// Bounded least-recently-used store of decoded frames. A capacity of 0
/// disables storage. `get` counts as use.
#[derive(Debug)]
pub struct FrameCache {
    capacity: usize,
    frames: HashMap<FrameKey, (DecodedFrame, u64)>,
    seq: u64,
}

impl FrameCache {
    pub fn new(capacity: usize) -> Self {
        FrameCache {
            capacity,
            frames: HashMap::new(),
            seq: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn get(&mut self, key: &FrameKey) -> Option<&DecodedFrame> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        match self.frames.get_mut(key) {
            Some(entry) => {
                entry.1 = seq;
                Some(&entry.0)
            }
            None => None,
        }
    }

    pub fn put(&mut self, key: FrameKey, frame: DecodedFrame) {
        if self.capacity == 0 {
            return;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        self.frames.insert(key, (frame, seq));
        while self.frames.len() > self.capacity {
            let oldest = self
                .frames
                .iter()
                .min_by_key(|(_, (_, s))| *s)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(oldest) => {
                    self.frames.remove(&oldest);
                }
                None => break,
            }
        }
    }

    /// Drop every cached frame for one file (e.g. after it is replaced).
    pub fn invalidate_path(&mut self, path: &Path) {
        self.frames.retain(|k, _| k.path != path);
    }

    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

// ---------------------------------------------------------------------------
// Native-first decode (Phase 1): AutoFrameSource, playback streams, caches
// ---------------------------------------------------------------------------

/// Which decoder produces frames: in-process native, or the FFmpeg
/// child-process fallback (only ever latched explicitly, never silent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeEngineKind {
    Native,
    Ffmpeg,
}

/// Maximum native decoders cached at once (one per path, LRU order).
/// Opening a new path past the cap evicts the least-recently-opened
/// decoder; a latched-fallback path drops its decoder immediately.
const MAX_CACHED_DECODERS: usize = 8;

/// Native-first [`FrameSource`]: tries the in-process Media Foundation
/// decoder per path and permanently latches that path to the FFmpeg
/// fallback on the first native failure (unsupported codec/container).
/// The active engine is always visible: [`Self::engine_detail`] names
/// the engine that served the last frame, including any native
/// degrade note (hardware decode unavailable, truncated seek index).
/// Decoders are cached per path (bounded, see `MAX_CACHED_DECODERS`);
/// a cached decoder keeps the `max_width` it was opened with (callers
/// rebuild this source when the preview-width setting changes, as the
/// desktop does on settings apply).
pub struct AutoFrameSource {
    native_enabled: bool,
    hw_accel: bool,
    ffmpeg: Option<FfmpegFrameSource>,
    decoders: HashMap<PathBuf, MediaFoundationDecoder>,
    decoder_order: VecDeque<PathBuf>,
    fallback_paths: HashSet<PathBuf>,
    last_engine: Option<DecodeEngineKind>,
    active_decoder: Option<PathBuf>,
}

impl AutoFrameSource {
    /// Source with an FFmpeg fallback; `native_enabled=false` skips
    /// Media Foundation entirely (Settings → Decode engine = FFmpeg).
    pub fn new_with_hw_accel(
        binaries: MediaBinaries,
        hw_accel: bool,
        native_enabled: bool,
    ) -> Self {
        AutoFrameSource {
            native_enabled,
            hw_accel,
            ffmpeg: Some(FfmpegFrameSource::new_with_hw_accel(binaries, hw_accel)),
            decoders: HashMap::new(),
            decoder_order: VecDeque::new(),
            fallback_paths: HashSet::new(),
            last_engine: None,
            active_decoder: None,
        }
    }

    /// Native-only source (no FFmpeg binaries available): native
    /// failures surface as typed decode errors naming the native cause.
    pub fn native_only(hw_accel: bool) -> Self {
        AutoFrameSource {
            native_enabled: true,
            hw_accel,
            ffmpeg: None,
            decoders: HashMap::new(),
            decoder_order: VecDeque::new(),
            fallback_paths: HashSet::new(),
            last_engine: None,
            active_decoder: None,
        }
    }

    /// Detail of the engine that served the last frame (or the
    /// preferred engine before the first frame) — shown in
    /// Settings → Engine ("Active decoder"). Native details include
    /// the software-decode marker and any degrade note recorded by
    /// the active decoder (e.g. hardware unavailable), so a fallback
    /// is never silently disguised as native.
    pub fn engine_detail(&self) -> String {
        match self.last_engine {
            Some(DecodeEngineKind::Ffmpeg) => "FFmpeg fallback".to_string(),
            Some(DecodeEngineKind::Native) => self.active_native_detail(),
            None if self.native_enabled => self.active_native_detail(),
            None => "FFmpeg fallback".to_string(),
        }
    }

    /// Native label plus degrade markers from the active decoder
    /// (software decode, hardware-failure note), when one is cached.
    fn active_native_detail(&self) -> String {
        let mut detail = "Native (Media Foundation)".to_string();
        if let Some(decoder) = self
            .active_decoder
            .as_ref()
            .and_then(|path| self.decoders.get(path))
        {
            if !decoder.hardware_accelerated() {
                detail.push_str(", software decode");
            }
            if let Some(note) = decoder.decode_note() {
                detail.push_str(&format!(" — {note}"));
            }
        }
        detail
    }

    fn native_frame_at(
        &mut self,
        path: &Path,
        tick: i64,
        max_width: Option<u32>,
    ) -> Result<DecodedFrame, String> {
        if !self.decoders.contains_key(path) {
            let created = MediaFoundationDecoder::with_options(
                path,
                MfOptions {
                    max_width,
                    hardware: self.hw_accel,
                },
            )
            .map_err(|err| err.to_string())?;
            self.decoders.insert(path.to_path_buf(), created);
            self.decoder_order.push_back(path.to_path_buf());
            while self.decoder_order.len() > MAX_CACHED_DECODERS {
                match self.decoder_order.pop_front() {
                    Some(evicted) => {
                        self.decoders.remove(&evicted);
                    }
                    None => break,
                }
            }
        }
        let decoder = &self.decoders[path];
        let frame = decoder
            .decode_at(MediaTime(tick.max(0)))
            .map_err(|err| err.to_string())?;
        Ok(DecodedFrame {
            width: frame.width,
            height: frame.height,
            bgra: frame.bgra,
        })
    }
}

impl FrameSource for AutoFrameSource {
    fn frame_at(
        &mut self,
        path: &Path,
        tick: i64,
        max_width: Option<u32>,
    ) -> Result<DecodedFrame, MediaError> {
        let tick = tick.max(0);
        let mut native_error: Option<String> = None;
        if self.native_enabled && !self.fallback_paths.contains(path) {
            match self.native_frame_at(path, tick, max_width) {
                Ok(frame) => {
                    self.last_engine = Some(DecodeEngineKind::Native);
                    self.active_decoder = Some(path.to_path_buf());
                    return Ok(frame);
                }
                Err(reason) => {
                    self.fallback_paths.insert(path.to_path_buf());
                    // The latch makes the cached decoder useless:
                    // drop it (and its COM/reader resources) now.
                    self.decoders.remove(path);
                    self.decoder_order.retain(|cached| cached != path);
                    if self.active_decoder.as_deref() == Some(path) {
                        self.active_decoder = None;
                    }
                    native_error = Some(reason);
                }
            }
        }
        match &mut self.ffmpeg {
            Some(ffmpeg) => match ffmpeg.frame_at(path, tick, max_width) {
                Ok(frame) => {
                    self.last_engine = Some(DecodeEngineKind::Ffmpeg);
                    Ok(frame)
                }
                Err(err) => Err(match native_error {
                    Some(reason) => MediaError::Decode {
                        path: path.to_path_buf(),
                        tick,
                        reason: format!(
                            "native decode failed ({reason}); FFmpeg fallback also failed: {err}"
                        ),
                    },
                    None => err,
                }),
            },
            None => Err(MediaError::Decode {
                path: path.to_path_buf(),
                tick,
                reason: format!(
                    "native decode failed: {}",
                    native_error.unwrap_or_else(|| {
                        "native decoding is disabled and no FFmpeg fallback is configured"
                            .to_string()
                    })
                ),
            }),
        }
    }
}

/// Upper bound on duplicate frames emitted for one source frame per
/// [`FpsResampler::push`] — a long source gap must not allocate minutes
/// of freeze frames in one call (the playback pump drops ahead anyway).
const MAX_RESAMPLER_DUPLICATES: usize = 240;

/// Maps source frames (arbitrary PTS) onto the project's output frame
/// grid: duplicates when the source is slower than the grid, drops
/// when faster. Pure logic; `pending` holds the latest source frame
/// not yet fully emitted for its slots.
#[derive(Debug)]
pub struct FpsResampler {
    next_out: i64,
    step: i64,
    pending: Option<(DecodedFrame, i64)>,
    started: bool,
}

impl FpsResampler {
    pub fn new(start_tick: i64, fps_num: u32, fps_den: u32) -> Self {
        let step = (crate::TICKS_PER_SECOND * i64::from(fps_den.max(1))
            / i64::from(fps_num.max(1)))
        .max(1);
        FpsResampler {
            next_out: start_tick,
            step,
            pending: None,
            started: false,
        }
    }

    /// Offer a source frame at `pts` ticks; returns the output frames
    /// whose grid slots precede `pts` (duplicates of the previous
    /// source frame). The offered frame becomes pending.
    pub fn push(&mut self, frame: DecodedFrame, pts: i64) -> Vec<DecodedFrame> {
        let mut out = Vec::new();
        if !self.started {
            self.started = true;
            // Anchor the grid at the first frame's own slot so a seek
            // shows that frame immediately instead of pre-roll.
            self.next_out = pts;
        }
        if let Some((pending_frame, _pending_pts)) = self.pending.take() {
            let mut emitted = 0usize;
            while self.next_out < pts && emitted < MAX_RESAMPLER_DUPLICATES {
                out.push(pending_frame.clone());
                self.next_out += self.step;
                emitted += 1;
            }
            if self.next_out < pts {
                // Gap beyond the duplicate cap: skip to the new frame.
                self.next_out = pts;
            }
        }
        self.pending = Some((frame, pts));
        out
    }

    /// End of stream: emit the pending frame once for its slot.
    pub fn finish(&mut self) -> Option<DecodedFrame> {
        let (frame, _pts) = self.pending.take()?;
        self.next_out += self.step;
        Some(frame)
    }
}

/// Sequential playback over the native MF stream, resampled onto the
/// project frame grid ([`FpsResampler`]). Mirrors
/// [`VideoPlaybackStream`] semantics: `None` means "not ready yet or
/// ended" — callers fall back to single-frame decode.
pub struct NativePlaybackStream {
    source: MfVideoStream,
    resampler: FpsResampler,
    ready: VecDeque<DecodedFrame>,
    flushed: bool,
}

impl NativePlaybackStream {
    pub fn new(source: MfVideoStream, start_tick: i64, fps_num: u32, fps_den: u32) -> Self {
        NativePlaybackStream {
            source,
            resampler: FpsResampler::new(start_tick, fps_num, fps_den),
            ready: VecDeque::new(),
            flushed: false,
        }
    }

    /// Pull source frames until at least one output frame is ready (or
    /// the source runs dry), then flush the resampler at end of stream.
    fn drain_source(&mut self) {
        while self.ready.is_empty() {
            match self.source.try_next_frame() {
                Some(frame) => {
                    let pts = frame.pts.as_ticks();
                    let decoded = DecodedFrame {
                        width: frame.width,
                        height: frame.height,
                        bgra: frame.bgra,
                    };
                    self.ready.extend(self.resampler.push(decoded, pts));
                }
                None => break,
            }
        }
        if self.source.is_finished() && !self.flushed {
            self.flushed = true;
            if let Some(last) = self.resampler.finish() {
                self.ready.push_back(last);
            }
        }
    }

    fn pull(&mut self) -> Option<DecodedFrame> {
        if self.ready.is_empty() {
            self.drain_source();
        }
        self.ready.pop_front()
    }

    pub fn try_next_frame(&mut self) -> Option<DecodedFrame> {
        self.pull()
    }

    /// Take a fatal stream error recorded by the reader thread, if any.
    /// The FFmpeg stream has no equivalent channel error, so this is
    /// native-only surface.
    pub fn take_stream_error(&mut self) -> Option<String> {
        self.source.take_stream_error()
    }

    pub fn next_frame_timeout(&mut self, timeout: std::time::Duration) -> Option<DecodedFrame> {
        if let Some(frame) = self.pull() {
            return Some(frame);
        }
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if let Some(frame) = self.ready.pop_front() {
                return Some(frame);
            }
            if self.source.is_finished() {
                if !self.flushed {
                    self.flushed = true;
                    if let Some(last) = self.resampler.finish() {
                        return Some(last);
                    }
                }
                return None;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match self.source.next_frame_timeout(remaining) {
                Some(frame) => {
                    let pts = frame.pts.as_ticks();
                    let decoded = DecodedFrame {
                        width: frame.width,
                        height: frame.height,
                        bgra: frame.bgra,
                    };
                    self.ready.extend(self.resampler.push(decoded, pts));
                }
                None => return self.ready.pop_front(),
            }
        }
    }

    /// True once the source ended, the resampler flushed, and every
    /// produced frame was handed out.
    pub fn is_finished(&self) -> bool {
        self.source.is_finished() && self.flushed && self.ready.is_empty()
    }

    pub fn width(&self) -> u32 {
        self.source.width()
    }

    pub fn height(&self) -> u32 {
        self.source.height()
    }
}

/// Unified sequential playback stream: native MF (resampled to the
/// project grid) or the FFmpeg child stream, chosen at open time.
pub enum PlaybackStream {
    Ffmpeg(VideoPlaybackStream),
    Native(NativePlaybackStream),
}

impl PlaybackStream {
    pub fn try_next_frame(&mut self) -> Option<DecodedFrame> {
        match self {
            PlaybackStream::Ffmpeg(stream) => stream.try_next_frame(),
            PlaybackStream::Native(stream) => stream.try_next_frame(),
        }
    }

    pub fn next_frame_timeout(&mut self, timeout: std::time::Duration) -> Option<DecodedFrame> {
        match self {
            PlaybackStream::Ffmpeg(stream) => stream.next_frame_timeout(timeout),
            PlaybackStream::Native(stream) => stream.next_frame_timeout(timeout),
        }
    }

    pub fn is_finished(&self) -> bool {
        match self {
            PlaybackStream::Ffmpeg(stream) => stream.is_finished(),
            PlaybackStream::Native(stream) => stream.is_finished(),
        }
    }

    pub fn width(&self) -> u32 {
        match self {
            PlaybackStream::Ffmpeg(stream) => stream.width,
            PlaybackStream::Native(stream) => stream.width(),
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            PlaybackStream::Ffmpeg(stream) => stream.height,
            PlaybackStream::Native(stream) => stream.height(),
        }
    }

    /// Take a fatal native stream error recorded by the MF reader
    /// thread, if any. The FFmpeg variant has no such channel: its
    /// reader simply ends the stream.
    pub fn take_stream_error(&mut self) -> Option<String> {
        match self {
            PlaybackStream::Ffmpeg(_) => None,
            PlaybackStream::Native(stream) => stream.take_stream_error(),
        }
    }
}

/// Open a sequential playback stream, native-first when `prefer_native`:
/// the Media Foundation stream (frames resampled onto the project grid
/// `fps_num/fps_den`) is tried first; on any native failure the FFmpeg
/// stream is opened instead and the native cause is chained into the
/// error if the fallback also fails — never a silent substitution.
/// Without `bins` and without a working native path this is a typed
/// decode error.
#[allow(clippy::too_many_arguments)]
pub fn open_playback_stream(
    bins: Option<&MediaBinaries>,
    path: &Path,
    start_tick: i64,
    max_w: u32,
    fps_num: u32,
    fps_den: u32,
    hw_accel: bool,
    prefer_native: bool,
) -> Result<PlaybackStream, MediaError> {
    let tick = start_tick.max(0);
    let mut native_error: Option<String> = None;
    if prefer_native {
        match MediaFoundationDecoder::with_options(
            path,
            MfOptions {
                max_width: Some(max_w),
                hardware: hw_accel,
            },
        ) {
            Ok(decoder) => match MfVideoStream::open(Arc::new(decoder), MediaTime(tick)) {
                Ok(source) => {
                    return Ok(PlaybackStream::Native(NativePlaybackStream::new(
                        source, tick, fps_num, fps_den,
                    )));
                }
                Err(err) => native_error = Some(err.to_string()),
            },
            Err(err) => native_error = Some(err.to_string()),
        }
    }
    let chain = |fallback: String| -> String {
        match &native_error {
            Some(reason) => format!("native stream failed ({reason}); {fallback}"),
            None => fallback,
        }
    };
    match bins {
        Some(bins) => {
            let info = probe_media(bins, path).map_err(|err| MediaError::Decode {
                path: path.to_path_buf(),
                tick,
                reason: chain(format!("FFmpeg fallback probe failed: {err}")),
            })?;
            VideoPlaybackStream::open_with_info(
                bins,
                path,
                &info,
                tick,
                VideoStreamConfig {
                    max_width: max_w,
                    fps_num,
                    fps_den,
                    hw_accel,
                },
            )
            .map(PlaybackStream::Ffmpeg)
            .map_err(|err| MediaError::Decode {
                path: path.to_path_buf(),
                tick,
                reason: chain(format!("FFmpeg fallback failed: {err}")),
            })
        }
        None => Err(MediaError::Decode {
            path: path.to_path_buf(),
            tick,
            reason: chain("no FFmpeg binaries available for fallback".to_string()),
        }),
    }
}

/// Byte-budgeted LRU store of decoded frames (Settings `cache_mb`
/// converted to bytes by the caller). A frame larger than the whole
/// budget is never stored; a budget of 0 disables storage. `get`
/// counts as use; replacing a key adjusts the accounted bytes.
#[derive(Debug)]
pub struct BoundedFrameCache {
    budget_bytes: usize,
    used_bytes: usize,
    frames: HashMap<FrameKey, (DecodedFrame, u64)>,
    seq: u64,
}

impl BoundedFrameCache {
    pub fn new(budget_bytes: usize) -> Self {
        BoundedFrameCache {
            budget_bytes,
            used_bytes: 0,
            frames: HashMap::new(),
            seq: 0,
        }
    }

    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn get(&mut self, key: &FrameKey) -> Option<&DecodedFrame> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        match self.frames.get_mut(key) {
            Some(entry) => {
                entry.1 = seq;
                Some(&entry.0)
            }
            None => None,
        }
    }

    pub fn put(&mut self, key: FrameKey, frame: DecodedFrame) {
        let bytes = frame.byte_len();
        if self.budget_bytes == 0 || bytes > self.budget_bytes {
            // Never stored — and drop any stale entry under this key so
            // a replaced oversized frame cannot resurrect old pixels.
            if let Some((old, _)) = self.frames.remove(&key) {
                self.used_bytes -= old.byte_len();
            }
            return;
        }
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        if let Some((old, _)) = self.frames.insert(key, (frame, seq)) {
            self.used_bytes -= old.byte_len();
        }
        self.used_bytes += bytes;
        while self.used_bytes > self.budget_bytes {
            let oldest = self
                .frames
                .iter()
                .min_by_key(|(_, (_, s))| *s)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(oldest) => {
                    if let Some((evicted, _)) = self.frames.remove(&oldest) {
                        self.used_bytes -= evicted.byte_len();
                    }
                }
                None => break,
            }
        }
    }

    /// Drop every cached frame for one file (e.g. after it is replaced).
    pub fn invalidate_path(&mut self, path: &Path) {
        self.frames.retain(|k, _| k.path != path);
        self.used_bytes = self
            .frames
            .values()
            .map(|(frame, _)| frame.byte_len())
            .sum();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_dims_never_upscales_and_preserves_aspect() {
        assert_eq!(scaled_dims(1920, 1080, None), (1920, 1080));
        assert_eq!(scaled_dims(1920, 1080, Some(3840)), (1920, 1080));
        assert_eq!(scaled_dims(1920, 1080, Some(960)), (960, 540));
        assert_eq!(scaled_dims(64, 48, Some(32)), (32, 24));
        assert_eq!(scaled_dims(640, 361, Some(320)), (320, 180));
    }

    fn stub_frame(w: u32) -> DecodedFrame {
        DecodedFrame {
            width: w,
            height: 1,
            bgra: vec![0; (w as usize) * 4],
        }
    }

    #[test]
    fn cache_evicts_least_recently_used() {
        let mut cache = FrameCache::new(2);
        let a = FrameKey::new(Path::new("a.mp4"), 0, 64);
        let b = FrameKey::new(Path::new("b.mp4"), 0, 64);
        let c = FrameKey::new(Path::new("c.mp4"), 0, 64);
        cache.put(a.clone(), stub_frame(64));
        cache.put(b.clone(), stub_frame(64));
        assert!(cache.get(&a).is_some()); // a is now most-recently used
        cache.put(c.clone(), stub_frame(64));
        assert_eq!(cache.len(), 2);
        assert!(cache.get(&b).is_none(), "b (LRU) should have been evicted");
        assert!(cache.get(&a).is_some());
        assert!(cache.get(&c).is_some());
    }

    #[test]
    fn cache_invalidate_path_removes_only_that_file() {
        let mut cache = FrameCache::new(8);
        cache.put(FrameKey::new(Path::new("a.mp4"), 0, 64), stub_frame(64));
        cache.put(FrameKey::new(Path::new("a.mp4"), 100, 64), stub_frame(64));
        cache.put(FrameKey::new(Path::new("b.mp4"), 0, 64), stub_frame(64));
        cache.invalidate_path(Path::new("a.mp4"));
        assert_eq!(cache.len(), 1);
        assert!(
            cache
                .get(&FrameKey::new(Path::new("b.mp4"), 0, 64))
                .is_some()
        );
    }

    #[test]
    fn cache_zero_capacity_stores_nothing() {
        let mut cache = FrameCache::new(0);
        cache.put(FrameKey::new(Path::new("a.mp4"), 0, 64), stub_frame(64));
        assert!(cache.is_empty());
    }

    /// Integration: decode real frames from a generated clip. Skipped when
    /// no ffmpeg is available on this machine.
    #[test]
    fn decodes_frame_at_tick_from_generated_clip() {
        let Some((binaries, path)) = crate::probe::tests::generated_fixture("decode") else {
            return;
        };
        let mut source = FfmpegFrameSource::new(binaries);
        let frame = source
            .frame_at(&path, crate::TICKS_PER_SECOND, None)
            .unwrap();
        assert_eq!((frame.width, frame.height), (64, 48));
        assert_eq!(frame.byte_len(), 64 * 48 * 4);

        let small = source
            .frame_at(&path, crate::TICKS_PER_SECOND, Some(32))
            .unwrap();
        assert_eq!((small.width, small.height), (32, 24));
        assert_eq!(small.byte_len(), 32 * 24 * 4);
        let _ = std::fs::remove_file(&path);
    }

    /// Integration: a persistent sequential stream decodes 60 consecutive
    /// frames (2s of 30fps video) faster than real time, with exact frame
    /// sizes and monotonic progression — the anti-stutter contract. The
    /// generated clip animates (testsrc), so frames must differ over time.
    /// Skipped when no ffmpeg is available on this machine.
    #[test]
    fn playback_stream_reads_60_frames_faster_than_realtime() {
        let Some(bins) = MediaBinaries::discover().ok() else {
            return;
        };
        let dir =
            std::env::temp_dir().join(format!("vicut-media-stream-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("stream.mp4");
        let gen_status = std::process::Command::new(&bins.ffmpeg)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=3:rate=30:size=64x48",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000:duration=3",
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
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("spawn ffmpeg fixture");
        assert!(gen_status.success(), "stream fixture generation failed");
        let info = probe_media(&bins, &path).expect("probe stream fixture");
        assert!(info.has_video && info.has_audio, "{info:?}");

        let config = VideoStreamConfig {
            max_width: 64,
            fps_num: 30,
            fps_den: 1,
            hw_accel: false,
        };
        let mut stream = VideoPlaybackStream::open_with_info(&bins, &path, &info, 0, config)
            .expect("open playback stream");
        assert_eq!((stream.width, stream.height), (64, 48));

        let started = std::time::Instant::now();
        let mut first: Option<Vec<u8>> = None;
        let mut last: Option<Vec<u8>> = None;
        for i in 0..60 {
            let frame = stream
                .next_frame_timeout(std::time::Duration::from_secs(5))
                .unwrap_or_else(|| panic!("frame {i} must arrive"));
            assert_eq!((frame.width, frame.height), (64, 48), "frame {i} dims");
            assert_eq!(frame.byte_len(), 64 * 48 * 4, "frame {i} exact byte size");
            if i == 0 {
                first = Some(frame.bgra.clone());
            }
            if i == 30 {
                assert!(
                    frame.bgra.iter().any(|b| *b != 0),
                    "mid-stream frame must be non-blank"
                );
            }
            last = Some(frame.bgra);
        }
        let elapsed = started.elapsed();
        assert_eq!(stream.frames_read(), 60);
        assert!(
            elapsed < std::time::Duration::from_millis(1_500),
            "60 frames (2s of video) must decode faster than real time, took {elapsed:?}"
        );
        assert_ne!(
            first, last,
            "testsrc animates: frame 0 and frame 59 must differ (monotonic progression)"
        );

        // Dropping mid-stream must terminate the child + threads promptly
        // (RAII guard + channel close + joins), never hang or orphan.
        let dropped_at = std::time::Instant::now();
        drop(stream);
        assert!(
            dropped_at.elapsed() < std::time::Duration::from_secs(2),
            "stream drop must stop the child promptly"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Acceptance (PLAN P0, scaled to the app's real preview path): a
    /// persistent stream fed by a 4K60 H.264 source must sustain
    /// real-time decode at preview resolution — 720 consecutive frames
    /// (12s of video) delivered faster than real time with exact frame
    /// sizes and zero dropped/duplicated slots (frames_read == 720, so
    /// index drift stays under one frame). Full-res 4K60 BGRA output
    /// was measured at ~62s for the same 720 frames on the dev machine
    /// (software decode, debug test profile) — the app never requests
    /// it: preview caps the longest edge (default 854px) and export
    /// uses its own filter graph. Ignored by default: fixture
    /// generation + decode take tens of seconds; run with
    /// `--ignored` on a machine with ffmpeg. The 10-minute soak stays
    /// a manual/hardware gate (see PLAN.md).
    #[test]
    #[ignore = "4K60 acceptance soak: generates and decodes 15s of 4K60, run explicitly with --ignored"]
    fn playback_stream_sustains_4k60_realtime() {
        let Some(bins) = MediaBinaries::discover().ok() else {
            return;
        };
        let dir =
            std::env::temp_dir().join(format!("vicut-media-4k-stream-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("uhd60.mp4");
        let gen_status = std::process::Command::new(&bins.ffmpeg)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=duration=15:rate=60:size=3840x2160",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("spawn ffmpeg fixture");
        assert!(gen_status.success(), "4K fixture generation failed");
        let info = probe_media(&bins, &path).expect("probe 4K fixture");
        assert_eq!((info.width, info.height), (3840, 2160), "{info:?}");

        let config = VideoStreamConfig {
            max_width: 854,
            fps_num: 60,
            fps_den: 1,
            hw_accel: false,
        };
        let mut stream = VideoPlaybackStream::open_with_info(&bins, &path, &info, 0, config)
            .expect("open 4K playback stream");
        assert_eq!((stream.width, stream.height), (854, 480));

        let started = std::time::Instant::now();
        let mut last_nonblank = false;
        for i in 0..720u64 {
            let frame = stream
                .next_frame_timeout(std::time::Duration::from_secs(10))
                .unwrap_or_else(|| panic!("4K frame {i} must arrive"));
            assert_eq!(frame.byte_len(), 854 * 480 * 4, "frame {i} exact byte size");
            if i == 719 {
                last_nonblank = frame.bgra.iter().any(|b| *b != 0);
            }
        }
        let elapsed = started.elapsed();
        assert_eq!(stream.frames_read(), 720, "no dropped or duplicated slots");
        assert!(last_nonblank, "frame 719 must be non-blank");
        assert!(
            elapsed < std::time::Duration::from_secs(12),
            "720 frames (12s of 4K60) must decode faster than real time, took {elapsed:?}"
        );
        drop(stream);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -- BoundedFrameCache (byte budget) -----------------------------------

    #[test]
    fn bounded_cache_evicts_by_bytes_not_count() {
        // stub_frame(25) is 100 bytes; budget fits two, never three.
        let mut cache = BoundedFrameCache::new(250);
        let a = FrameKey::new(Path::new("a.mp4"), 0, 25);
        let b = FrameKey::new(Path::new("b.mp4"), 0, 25);
        let c = FrameKey::new(Path::new("c.mp4"), 0, 25);
        cache.put(a.clone(), stub_frame(25));
        cache.put(b.clone(), stub_frame(25));
        assert_eq!(cache.used_bytes(), 200);
        assert!(cache.get(&a).is_some()); // a is now most-recently used
        cache.put(c.clone(), stub_frame(25));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.used_bytes(), 200);
        assert!(cache.get(&b).is_none(), "b (LRU by bytes) evicted");
        assert!(cache.get(&a).is_some());
        assert!(cache.get(&c).is_some());
    }

    #[test]
    fn bounded_cache_never_stores_oversized_or_zero_budget() {
        let mut small = BoundedFrameCache::new(100);
        let key = FrameKey::new(Path::new("a.mp4"), 0, 26);
        small.put(key.clone(), stub_frame(26)); // 104 bytes > budget
        assert!(small.is_empty());
        assert_eq!(small.used_bytes(), 0);
        assert!(small.get(&key).is_none());

        let mut disabled = BoundedFrameCache::new(0);
        disabled.put(key.clone(), stub_frame(1));
        assert!(disabled.is_empty(), "zero budget disables storage");
    }

    #[test]
    fn bounded_cache_replace_adjusts_used_bytes() {
        let mut cache = BoundedFrameCache::new(1_000);
        let key = FrameKey::new(Path::new("a.mp4"), 0, 25);
        cache.put(key.clone(), stub_frame(25)); // 100 bytes
        assert_eq!(cache.used_bytes(), 100);
        cache.put(key.clone(), stub_frame(50)); // 200 bytes, same key
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.used_bytes(), 200);
        // Replacing with an oversized frame drops the stale entry too.
        cache.put(key.clone(), stub_frame(300)); // 1200 bytes > budget
        assert!(cache.is_empty());
        assert_eq!(cache.used_bytes(), 0);
        assert!(cache.get(&key).is_none());
    }

    #[test]
    fn bounded_cache_invalidate_path_drops_only_that_file() {
        let mut cache = BoundedFrameCache::new(1_000);
        let a1 = FrameKey::new(Path::new("a.mp4"), 0, 25);
        let a2 = FrameKey::new(Path::new("a.mp4"), 4_000, 25);
        let b = FrameKey::new(Path::new("b.mp4"), 0, 25);
        cache.put(a1, stub_frame(25));
        cache.put(a2, stub_frame(25));
        cache.put(b.clone(), stub_frame(25));
        cache.invalidate_path(Path::new("a.mp4"));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.used_bytes(), 100);
        assert!(cache.get(&b).is_some());
    }

    // -- FpsResampler -------------------------------------------------------

    #[test]
    fn fps_resampler_drops_frames_on_slower_grid() {
        // 60 fps source (step 2000) onto a 30 fps grid (step 4000):
        // alternate frames drop.
        let mut r = FpsResampler::new(0, 30, 1);
        assert!(r.push(stub_frame(1), 0).is_empty());
        assert_eq!(r.push(stub_frame(2), 2_000), vec![stub_frame(1)]);
        assert!(r.push(stub_frame(3), 4_000).is_empty());
        assert_eq!(r.push(stub_frame(4), 6_000), vec![stub_frame(3)]);
        assert_eq!(r.finish(), Some(stub_frame(4)));
        assert_eq!(r.finish(), None, "finish emits the pending frame once");
    }

    #[test]
    fn fps_resampler_duplicates_on_faster_grid() {
        // 30 fps source (step 4000) onto a 60 fps grid (step 2000):
        // each frame shows twice.
        let mut r = FpsResampler::new(0, 60, 1);
        assert!(r.push(stub_frame(1), 0).is_empty());
        assert_eq!(
            r.push(stub_frame(2), 4_000),
            vec![stub_frame(1), stub_frame(1)]
        );
        assert_eq!(
            r.push(stub_frame(3), 8_000),
            vec![stub_frame(2), stub_frame(2)]
        );
        assert_eq!(r.finish(), Some(stub_frame(3)));
    }

    #[test]
    fn fps_resampler_first_frame_anchors_grid() {
        // start_tick must not cause pre-roll: the grid anchors at the
        // first frame's own PTS.
        let mut r = FpsResampler::new(999_999, 30, 1);
        assert!(r.push(stub_frame(7), 5_000).is_empty());
        assert_eq!(r.push(stub_frame(9), 9_000), vec![stub_frame(7)]);
        assert_eq!(r.finish(), Some(stub_frame(9)));
    }

    // -- AutoFrameSource -----------------------------------------------------

    #[test]
    fn auto_source_native_only_failure_is_typed_and_latched() {
        let mut source = AutoFrameSource::native_only(false);
        assert_eq!(
            source.engine_detail(),
            "Native (Media Foundation)",
            "pre-decode detail names the preferred native engine"
        );
        let missing = Path::new("vicut-definitely-missing-phase1-test.mp4");
        let err = source.frame_at(missing, 0, None).unwrap_err();
        match err {
            MediaError::Decode { reason, .. } => assert!(
                reason.contains("native decode failed"),
                "reason must name the native failure: {reason}"
            ),
            other => panic!("expected typed Decode error, got {other:?}"),
        }
        assert!(
            source.fallback_paths.contains(missing),
            "failed path must latch to the fallback engine"
        );
    }
}
