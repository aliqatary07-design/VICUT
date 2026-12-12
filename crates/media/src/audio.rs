//! Audio decoding and timeline mixing into stereo PCM.
//!
//! [`decode_audio_pcm`] runs ffmpeg as a child process and captures raw
//! `f32le` stereo samples; [`mix_audio_window`] is a pure function that
//! renders any timeline window from decoded buffers (source offsets, speed
//! resampling by linear interpolation, volume, fades, final clamp).
//! [`AudioCache`] memoizes decoded files by byte budget so scrubbing and
//! replaying never re-decode the same asset at the same sample rate.
//!
//! This module stays 100% pure Rust: no audio-hardware or C-FFI crates.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use crate::TICKS_PER_SECOND;
use crate::error::MediaError;
use crate::process::{MediaBinaries, os_args, push_path};

/// Decoded stereo audio: interleaved `L, R` samples at `sample_rate`.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    /// Channel count of `samples` (2 = stereo interleaved).
    pub channels: u16,
    pub samples: Vec<f32>,
    /// First source tick covered by `samples` (0 for whole-file decodes;
    /// range decodes start mid-stream).
    pub source_start_ticks: i64,
}

impl DecodedAudio {
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }

    /// Duration in shared timeline ticks (120_000 per second).
    pub fn duration_ticks(&self) -> i64 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.frames() as f64 * TICKS_PER_SECOND as f64 / self.sample_rate as f64).round() as i64
    }

    pub(crate) fn byte_len(&self) -> usize {
        self.samples.len() * std::mem::size_of::<f32>()
    }
}

/// Decode a file's audio stream to stereo `f32le` PCM at `sample_rate` via
/// `ffmpeg -i <path> -vn -ac 2 -ar <sample_rate> -f f32le pipe:1`
/// (whole file; see [`decode_audio_pcm_range`] for windowed decodes).
pub fn decode_audio_pcm(
    bins: &MediaBinaries,
    path: &Path,
    sample_rate: u32,
) -> Result<DecodedAudio, MediaError> {
    decode_audio_pcm_inner(bins, path, sample_rate, None, None)
}

/// Decode only `[start_ticks, start_ticks + duration_ticks)` of the audio
/// stream (input-seek `-ss` before `-i`, accurate to the sample) so
/// playback chunks neither decode nor buffer whole files. The returned
/// buffer's [`DecodedAudio::source_start_ticks`] is `start_ticks`, which
/// the mixer accounts for.
pub fn decode_audio_pcm_range(
    bins: &MediaBinaries,
    path: &Path,
    sample_rate: u32,
    start_ticks: i64,
    duration_ticks: i64,
) -> Result<DecodedAudio, MediaError> {
    decode_audio_pcm_inner(
        bins,
        path,
        sample_rate,
        Some(start_ticks.max(0)),
        Some(duration_ticks.max(0)),
    )
}

fn decode_audio_pcm_inner(
    bins: &MediaBinaries,
    path: &Path,
    sample_rate: u32,
    start_ticks: Option<i64>,
    duration_ticks: Option<i64>,
) -> Result<DecodedAudio, MediaError> {
    if sample_rate == 0 {
        return Err(MediaError::invalid_media(
            path,
            "sample rate must be positive",
        ));
    }
    let rate = sample_rate.to_string();
    let mut args = os_args(&["-nostdin", "-v", "error", "-threads", "2"]);
    if let Some(start) = start_ticks {
        let seconds = format!("{:.6}", crate::ticks_to_seconds(start));
        args.extend(os_args(&["-ss", &seconds]));
    }
    args.extend(os_args(&["-i"]));
    push_path(&mut args, path);
    args.extend(os_args(&["-vn", "-ac", "2", "-ar", &rate]));
    if let Some(duration) = duration_ticks {
        let seconds = format!("{:.6}", crate::ticks_to_seconds(duration));
        args.extend(os_args(&["-t", &seconds]));
    }
    args.extend(os_args(&["-f", "f32le", "pipe:1"]));
    let bytes = bins.ffmpeg_stdout(&args)?;
    // One stereo f32 frame is 2 channels * 4 bytes.
    if bytes.len() % 8 != 0 {
        return Err(MediaError::Decode {
            path: path.to_path_buf(),
            tick: start_ticks.unwrap_or(0),
            reason: format!(
                "ffmpeg produced {} bytes, not a whole number of stereo f32 frames",
                bytes.len()
            ),
        });
    }
    let samples = bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Ok(DecodedAudio {
        sample_rate,
        channels: 2,
        samples,
        source_start_ticks: start_ticks.unwrap_or(0),
    })
}

/// Byte-capped LRU cache of decoded audio keyed by
/// `(path, sample_rate, start_tick)` — range decodes starting at different
/// source positions never alias each other.
#[derive(Debug)]
pub struct AudioCache {
    capacity_bytes: usize,
    entries: VecDeque<(PathBuf, u32, i64, DecodedAudio)>,
    bytes: usize,
}

impl AudioCache {
    pub fn new(capacity_bytes: usize) -> Self {
        AudioCache {
            capacity_bytes,
            entries: VecDeque::new(),
            bytes: 0,
        }
    }

    pub fn capacity_bytes(&self) -> usize {
        self.capacity_bytes
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Look up an entry, marking it most-recently-used.
    pub fn get(&mut self, path: &Path, sample_rate: u32, start_tick: i64) -> Option<&DecodedAudio> {
        let pos = self.entries.iter().position(|(p, sr, start, _)| {
            p.as_path() == path && *sr == sample_rate && *start == start_tick
        })?;
        let entry = self.entries.remove(pos)?;
        self.entries.push_back(entry);
        self.entries.back().map(|(_, _, _, audio)| audio)
    }

    /// Store an entry, evicting least-recently-used entries until the byte
    /// budget fits. An entry larger than the whole budget is not stored.
    pub fn put(&mut self, path: &Path, sample_rate: u32, start_tick: i64, audio: DecodedAudio) {
        if let Some(pos) = self.entries.iter().position(|(p, sr, start, _)| {
            p.as_path() == path && *sr == sample_rate && *start == start_tick
        }) {
            let (_, _, _, old) = self.entries.remove(pos).expect("position from search");
            self.bytes -= old.byte_len();
        }
        let size = audio.byte_len();
        if size > self.capacity_bytes {
            return;
        }
        while self.bytes + size > self.capacity_bytes {
            match self.entries.pop_front() {
                Some((_, _, _, evicted)) => self.bytes -= evicted.byte_len(),
                None => break,
            }
        }
        self.bytes += size;
        self.entries
            .push_back((path.to_path_buf(), sample_rate, start_tick, audio));
    }

    /// Drop every sample-rate variant cached for `path` (relink/remove).
    pub fn invalidate_path(&mut self, path: &Path) {
        let mut kept = VecDeque::with_capacity(self.entries.len());
        let mut bytes = 0usize;
        for entry in self.entries.drain(..) {
            if entry.0.as_path() != path {
                bytes += entry.3.byte_len();
                kept.push_back(entry);
            }
        }
        self.entries = kept;
        self.bytes = bytes;
    }
}

/// One timeline clip's audio contribution, in shared ticks.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioMixSegment {
    pub path: PathBuf,
    pub timeline_start_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    pub speed: f64,
    pub volume: f32,
    pub fade_in_ticks: i64,
    pub fade_out_ticks: i64,
}

fn ticks_to_frames(ticks: i64, sample_rate: u32) -> i64 {
    if sample_rate == 0 || ticks <= 0 {
        return 0;
    }
    (ticks as f64 * sample_rate as f64 / TICKS_PER_SECOND as f64).round() as i64
}

/// Bilinear sample of one decoded buffer at fractional frame `pos`.
/// Returns `(left, right)`; mono buffers duplicate into both channels and
/// positions outside the buffer read as silence.
fn sample_stereo(audio: &DecodedAudio, pos: f64) -> (f64, f64) {
    let frames = audio.frames();
    if frames == 0 || !pos.is_finite() || pos < 0.0 || pos > (frames - 1) as f64 {
        return (0.0, 0.0);
    }
    let i0 = pos.floor() as usize;
    let frac = pos - i0 as f64;
    let i1 = (i0 + 1).min(frames - 1);
    let ch = audio.channels.max(1) as usize;
    let at = |frame: usize, channel: usize| -> f64 {
        let idx = frame * ch + channel.min(ch - 1);
        audio.samples.get(idx).copied().unwrap_or(0.0) as f64
    };
    let read = |channel: usize| at(i0, channel) * (1.0 - frac) + at(i1, channel) * frac;
    if audio.channels >= 2 {
        (read(0), read(1))
    } else {
        let mono = read(0);
        (mono, mono)
    }
}

/// Mix `segments` (each paired with its decoded audio) into a stereo
/// interleaved buffer covering
/// `[window_start_ticks, window_start_ticks + window_duration_ticks)` at
/// `sample_rate`. Supports per-segment source offsets, speed (linear
/// interpolation resampling), volume, and linear fades; the summed result
/// is clamped to `-1.0..=1.0` (non-finite samples become silence).
pub fn mix_audio_window(
    segments: &[(&AudioMixSegment, &DecodedAudio)],
    window_start_ticks: i64,
    window_duration_ticks: i64,
    sample_rate: u32,
) -> Vec<f32> {
    if sample_rate == 0 || window_duration_ticks <= 0 {
        return Vec::new();
    }
    let frames = ticks_to_frames(window_duration_ticks, sample_rate);
    if frames <= 0 {
        return Vec::new();
    }
    let frames = frames as usize;
    let mut out = vec![0f32; frames * 2];
    let window_end = window_start_ticks + window_duration_ticks;

    for (seg, audio) in segments {
        if seg.duration_ticks <= 0
            || audio.channels == 0
            || audio.sample_rate == 0
            || audio.frames() == 0
            || !seg.speed.is_finite()
            || seg.speed <= 0.0
        {
            continue;
        }
        let seg_end = seg.timeline_start_ticks + seg.duration_ticks;
        let ov_start = seg.timeline_start_ticks.max(window_start_ticks);
        let ov_end = seg_end.min(window_end);
        if ov_start >= ov_end {
            continue;
        }
        let out_frame0 = ticks_to_frames(ov_start - window_start_ticks, sample_rate) as usize;
        let ov_frames = ticks_to_frames(ov_end - ov_start, sample_rate) as usize;
        // Source frame position (decoded-sample-rate domain) at ov_start.
        let src_tick_at_ov =
            seg.source_in_ticks as f64 + (ov_start - seg.timeline_start_ticks) as f64 * seg.speed;
        // Range-decoded buffers start mid-stream; shift into buffer space
        // (positions before the buffer read as silence via `sample_stereo`).
        let src_pos0 = (src_tick_at_ov - audio.source_start_ticks as f64)
            * audio.sample_rate as f64
            / TICKS_PER_SECOND as f64;
        let step = seg.speed * audio.sample_rate as f64 / sample_rate as f64;
        let volume = if seg.volume.is_finite() {
            seg.volume.max(0.0) as f64
        } else {
            0.0
        };

        for i in 0..ov_frames {
            let out_idx = out_frame0 + i;
            if out_idx >= frames {
                break;
            }
            // Fractional timeline tick of this output frame (envelope domain).
            let tick = ov_start as f64 + i as f64 * TICKS_PER_SECOND as f64 / sample_rate as f64;
            let rel = tick - seg.timeline_start_ticks as f64;
            let mut env = 1.0f64;
            if seg.fade_in_ticks > 0 && rel < seg.fade_in_ticks as f64 {
                env = env.min(rel / seg.fade_in_ticks as f64);
            }
            let remaining = seg.duration_ticks as f64 - rel;
            if seg.fade_out_ticks > 0 && remaining < seg.fade_out_ticks as f64 {
                env = env.min((remaining / seg.fade_out_ticks as f64).max(0.0));
            }
            let gain = volume * env.clamp(0.0, 1.0);
            if gain == 0.0 {
                continue;
            }
            let (l, r) = sample_stereo(audio, src_pos0 + i as f64 * step);
            out[out_idx * 2] += (l * gain) as f32;
            out[out_idx * 2 + 1] += (r * gain) as f32;
        }
    }

    for s in &mut out {
        *s = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests run at 12_000 Hz so 10 ticks == 1 frame exactly.
    const SR: u32 = 12_000;

    fn decoded(frames: usize, value: impl Fn(usize) -> f32) -> DecodedAudio {
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = value(i);
            samples.push(v);
            samples.push(v);
        }
        DecodedAudio {
            sample_rate: SR,
            channels: 2,
            samples,
            source_start_ticks: 0,
        }
    }

    fn seg(start: i64, duration: i64) -> AudioMixSegment {
        AudioMixSegment {
            path: PathBuf::from("clip.mp4"),
            timeline_start_ticks: start,
            duration_ticks: duration,
            source_in_ticks: 0,
            speed: 1.0,
            volume: 1.0,
            fade_in_ticks: 0,
            fade_out_ticks: 0,
        }
    }

    fn frame(out: &[f32], idx: usize) -> f32 {
        out[idx * 2]
    }

    #[test]
    fn placement_respects_timeline_offset() {
        let audio = decoded(10, |_| 0.5);
        let s = seg(100, 100); // frames 10..20 of the window
        let out = mix_audio_window(&[(&s, &audio)], 0, 300, SR);
        assert_eq!(out.len(), 60); // 30 frames stereo
        for i in 0..10 {
            assert_eq!(frame(&out, i), 0.0, "frame {i} before segment");
        }
        for i in 10..20 {
            assert!((frame(&out, i) - 0.5).abs() < 1e-6, "frame {i}");
        }
        for i in 20..30 {
            assert_eq!(frame(&out, i), 0.0, "frame {i} after segment");
        }
    }

    #[test]
    fn two_tracks_sum_and_clamp() {
        let audio = decoded(10, |_| 0.8);
        let a = seg(0, 100);
        let b = seg(0, 100);
        let out = mix_audio_window(&[(&a, &audio), (&b, &audio)], 0, 100, SR);
        assert_eq!(out.len(), 20);
        for i in 0..10 {
            assert!(
                (frame(&out, i) - 1.0).abs() < 1e-6,
                "0.8 + 0.8 clamps to 1.0"
            );
        }
    }

    #[test]
    fn volume_scales_samples() {
        let audio = decoded(10, |_| 0.8);
        let mut s = seg(0, 100);
        s.volume = 0.5;
        let out = mix_audio_window(&[(&s, &audio)], 0, 100, SR);
        for i in 0..10 {
            assert!((frame(&out, i) - 0.4).abs() < 1e-6, "frame {i}");
            assert!((out[i * 2 + 1] - 0.4).abs() < 1e-6, "right channel {i}");
        }
    }

    #[test]
    fn fade_in_ramps_linearly() {
        let audio = decoded(10, |_| 1.0);
        let mut s = seg(0, 100);
        s.fade_in_ticks = 100; // whole segment is the ramp
        let out = mix_audio_window(&[(&s, &audio)], 0, 100, SR);
        assert!(frame(&out, 0).abs() < 1e-6, "starts at silence");
        assert!(
            (frame(&out, 5) - 0.5).abs() < 1e-4,
            "midpoint {} ",
            frame(&out, 5)
        );
        assert!(
            (frame(&out, 9) - 0.9).abs() < 1e-4,
            "near end {}",
            frame(&out, 9)
        );
    }

    #[test]
    fn fade_out_ramps_down_to_silence() {
        let audio = decoded(10, |_| 1.0);
        let mut s = seg(0, 100);
        s.fade_out_ticks = 100;
        let out = mix_audio_window(&[(&s, &audio)], 0, 100, SR);
        assert!((frame(&out, 0) - 1.0).abs() < 1e-4);
        assert!(
            (frame(&out, 5) - 0.5).abs() < 1e-4,
            "midpoint {}",
            frame(&out, 5)
        );
        assert!(
            frame(&out, 9) < 0.15,
            "near silence at end: {}",
            frame(&out, 9)
        );
    }

    #[test]
    fn speed_two_resamples_every_other_frame() {
        let audio = decoded(10, |i| i as f32 / 100.0);
        let mut s = seg(0, 50); // 5 output frames at 2x
        s.speed = 2.0;
        let out = mix_audio_window(&[(&s, &audio)], 0, 50, SR);
        assert_eq!(out.len(), 10);
        for k in 0..5 {
            let expected = (2 * k) as f32 / 100.0;
            assert!(
                (frame(&out, k) - expected).abs() < 1e-6,
                "frame {k}: {} vs {expected}",
                frame(&out, k)
            );
        }
    }

    #[test]
    fn source_in_offsets_the_read_position() {
        let audio = decoded(10, |i| i as f32 / 100.0);
        let mut s = seg(0, 50);
        s.source_in_ticks = 30; // 3 frames in
        let out = mix_audio_window(&[(&s, &audio)], 0, 50, SR);
        assert!((frame(&out, 0) - 0.03).abs() < 1e-6);
        assert!((frame(&out, 1) - 0.04).abs() < 1e-6);
    }

    #[test]
    fn cache_evicts_lru_by_bytes_and_invalidates_paths() {
        // Each entry: 10 frames stereo = 20 floats = 80 bytes. Budget 160.
        let mut cache = AudioCache::new(160);
        let a = decoded(10, |_| 0.1);
        let b = decoded(10, |_| 0.2);
        let c = decoded(10, |_| 0.3);
        cache.put(Path::new("a.wav"), SR, 0, a);
        cache.put(Path::new("b.wav"), SR, 0, b);
        assert_eq!(cache.len(), 2);
        // Touch A so B becomes least-recently-used, then insert C.
        assert!(cache.get(Path::new("a.wav"), SR, 0).is_some());
        cache.put(Path::new("c.wav"), SR, 0, c);
        assert!(cache.get(Path::new("b.wav"), SR, 0).is_none(), "B evicted");
        assert!(cache.get(Path::new("a.wav"), SR, 0).is_some(), "A kept");
        assert!(cache.bytes() <= 160);
        cache.invalidate_path(Path::new("a.wav"));
        assert!(cache.get(Path::new("a.wav"), SR, 0).is_none());
        assert!(cache.get(Path::new("c.wav"), SR, 0).is_some());
    }

    #[test]
    fn cache_never_stores_oversized_entries() {
        let mut cache = AudioCache::new(8);
        cache.put(Path::new("big.wav"), SR, 0, decoded(10, |_| 0.5));
        assert!(cache.is_empty());
    }

    #[test]
    fn range_buffer_offset_shifts_the_read_position() {
        // Buffer covers source ticks [30, 130); the segment's source_in is
        // also 30, so window frame 0 must read buffer frame 0.
        let mut audio = decoded(10, |i| i as f32 / 100.0);
        audio.source_start_ticks = 30;
        let mut s = seg(0, 50);
        s.source_in_ticks = 30;
        let out = mix_audio_window(&[(&s, &audio)], 0, 50, SR);
        assert!(
            (frame(&out, 0) - 0.0).abs() < 1e-6,
            "frame 0 = buffer frame 0"
        );
        assert!(
            (frame(&out, 1) - 0.01).abs() < 1e-6,
            "frame 1 = buffer frame 1"
        );
    }

    #[test]
    fn cache_keys_include_the_range_start() {
        let mut cache = AudioCache::new(1_000_000);
        cache.put(Path::new("a.wav"), SR, 0, decoded(10, |_| 0.1));
        cache.put(Path::new("a.wav"), SR, 500, decoded(10, |_| 0.2));
        assert_eq!(cache.len(), 2, "different range starts coexist");
        assert!(cache.get(Path::new("a.wav"), SR, 0).is_some());
        assert!(cache.get(Path::new("a.wav"), SR, 500).is_some());
        assert!(cache.get(Path::new("a.wav"), SR, 999).is_none());
    }

    fn generated_sine_mp4(dir: &Path) -> Option<PathBuf> {
        let bins = MediaBinaries::discover().ok()?;
        let out = dir.join("tone.mp4");
        let graph = "color=c=red:s=64x48:r=30:d=1[v];sine=frequency=440:sample_rate=44100:d=1,volume=0.9[a]";
        let mut args = os_args(&["-v", "error", "-y", "-f", "lavfi", "-i", graph]);
        args.extend(os_args(&[
            "-map",
            "[v]",
            "-map",
            "[a]",
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
            "-shortest",
        ]));
        push_path(&mut args, &out);
        let status = std::process::Command::new(&bins.ffmpeg)
            .args(&args)
            .status()
            .ok()?;
        if status.success() && out.is_file() {
            Some(out)
        } else {
            None
        }
    }

    #[test]
    fn decode_and_mix_real_sine_with_fade_in() {
        let dir =
            std::env::temp_dir().join(format!("vicut-media-audio-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let Some(bins) = MediaBinaries::discover().ok() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let Some(path) = generated_sine_mp4(&dir) else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };

        let audio = decode_audio_pcm(&bins, &path, 8_000).expect("decode sine fixture");
        assert_eq!(audio.sample_rate, 8_000);
        assert_eq!(audio.channels, 2);
        let expected = 8_000usize;
        let frames = audio.frames();
        assert!(
            frames.abs_diff(expected) <= expected / 10,
            "≈1s of audio at 8kHz, got {frames} frames"
        );
        let rms = (audio
            .samples
            .iter()
            .map(|s| (*s as f64).powi(2))
            .sum::<f64>()
            / audio.samples.len() as f64)
            .sqrt();
        assert!(rms > 0.1, "sine should be clearly audible, rms={rms}");

        let mut s = seg(0, TICKS_PER_SECOND);
        s.path = path.clone();
        s.fade_in_ticks = TICKS_PER_SECOND / 2;
        let out = mix_audio_window(&[(&s, &audio)], 0, TICKS_PER_SECOND, 8_000);
        assert_eq!(out.len(), 16_000);
        // Fade-in: first frame silent, second half reaches full sine level.
        assert!(
            out[0].abs() < 1e-6 && out[1].abs() < 1e-6,
            "fade starts at 0"
        );
        let late_rms = (out[8_000..]
            .iter()
            .map(|x| (*x as f64).powi(2))
            .sum::<f64>()
            / out[8_000..].len() as f64)
            .sqrt();
        assert!(late_rms > 0.2, "second half at full level, rms={late_rms}");
        let early_rms = (out[..4_000]
            .iter()
            .map(|x| (*x as f64).powi(2))
            .sum::<f64>()
            / 4_000f64)
            .sqrt();
        assert!(
            early_rms < late_rms * 0.6,
            "ramp is quieter early: {early_rms} vs {late_rms}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn range_decode_is_non_silent_at_start_and_mid_clip() {
        let dir =
            std::env::temp_dir().join(format!("vicut-media-audio-range-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let Some(bins) = MediaBinaries::discover().ok() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let Some(path) = generated_sine_mp4(&dir) else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };

        for (start, label) in [(0_i64, "t=0"), (TICKS_PER_SECOND / 2, "mid-clip")] {
            let audio = decode_audio_pcm_range(&bins, &path, 8_000, start, TICKS_PER_SECOND / 2)
                .expect("range decode of sine fixture");
            assert_eq!(audio.source_start_ticks, start, "{label} start offset");
            let frames = audio.frames();
            assert!(
                frames.abs_diff(4_000) <= 400,
                "{label}: expected ≈0.5s (4000 frames), got {frames}"
            );
            let rms = (audio
                .samples
                .iter()
                .map(|s| (*s as f64).powi(2))
                .sum::<f64>()
                / audio.samples.len() as f64)
                .sqrt();
            assert!(rms > 0.05, "{label} range must be non-silent, rms={rms}");

            // The mixer must read this mid-stream buffer at the right place:
            // a segment starting at the range start reads buffer frame 0.
            let mut s = seg(0, TICKS_PER_SECOND / 2);
            s.path = path.clone();
            s.source_in_ticks = start;
            let out = mix_audio_window(&[(&s, &audio)], 0, TICKS_PER_SECOND / 2, 8_000);
            let out_rms = (out[..2_000]
                .iter()
                .map(|x| (*x as f64).powi(2))
                .sum::<f64>()
                / 2_000f64)
                .sqrt();
            assert!(
                out_rms > 0.05,
                "{label}: mixed window must be non-silent, rms={out_rms}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
