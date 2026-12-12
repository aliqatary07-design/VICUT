//! Seekable frame decoding for the preview monitor.
//!
//! Phase 1 implementation is a child-process `ffmpeg` decoder:
//! `ffmpeg -ss <t> -i <file> -frames:v 1 -vf scale=…,format=bgra
//! -f rawvideo pipe:1`. Input seeking decodes-and-discards to the exact
//! timestamp, so `frame_at` is frame-accurate at the cost of one process
//! spawn per seek. The [`FrameSource`] trait is the seam where a future
//! in-process (FFI) decoder can be dropped in without touching callers;
//! [`FrameCache`] bounds how many decoded frames are kept around a
//! playhead so scrubbing does not respawn for nearby timestamps.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};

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
    let mut args = os_args(&["-nostdin", "-v", "error", "-threads", "2"]);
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
        let mut args = os_args(&["-nostdin", "-hide_banner", "-v", "error", "-threads", "2"]);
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
                        let frame = DecodedFrame {
                            width: w,
                            height: h,
                            bgra: buf.clone(),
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
    frames: HashMap<FrameKey, DecodedFrame>,
    recency: VecDeque<FrameKey>,
}

impl FrameCache {
    pub fn new(capacity: usize) -> Self {
        FrameCache {
            capacity,
            frames: HashMap::new(),
            recency: VecDeque::new(),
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
        if self.frames.contains_key(key) {
            self.touch(key);
            self.frames.get(key)
        } else {
            None
        }
    }

    pub fn put(&mut self, key: FrameKey, frame: DecodedFrame) {
        if self.capacity == 0 {
            return;
        }
        let is_new = !self.frames.contains_key(&key);
        self.frames.insert(key.clone(), frame);
        self.touch(&key);
        if is_new {
            while self.frames.len() > self.capacity {
                match self.recency.pop_front() {
                    Some(oldest) => {
                        self.frames.remove(&oldest);
                    }
                    None => break,
                }
            }
        }
    }

    /// Drop every cached frame for one file (e.g. after it is replaced).
    pub fn invalidate_path(&mut self, path: &Path) {
        self.frames.retain(|k, _| k.path != path);
        self.recency.retain(|k| k.path != path);
    }

    pub fn clear(&mut self) {
        self.frames.clear();
        self.recency.clear();
    }

    fn touch(&mut self, key: &FrameKey) {
        if let Some(pos) = self.recency.iter().position(|k| k == key) {
            self.recency.remove(pos);
        }
        self.recency.push_back(key.clone());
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
}
