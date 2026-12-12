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
}

impl FfmpegFrameSource {
    pub fn new(binaries: MediaBinaries) -> Self {
        FfmpegFrameSource {
            binaries,
            probe_cache: HashMap::new(),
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
        decode_frame_with_info(&self.binaries, path, &info, tick, max_width)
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
    decode_frame_with_info(binaries, path, &info, tick, max_width)
}

fn decode_frame_with_info(
    binaries: &MediaBinaries,
    path: &Path,
    info: &MediaInfo,
    tick: i64,
    max_width: Option<u32>,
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
    let mut args = os_args(&[
        "-nostdin", "-v", "error", "-threads", "2", "-ss", &seconds, "-i",
    ]);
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
}
