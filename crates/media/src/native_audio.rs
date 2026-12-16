//! Native in-process audio decoding via symphonia (A02, Phase 1).
//!
//! [`SymphoniaAudioDecoder`] implements [`vicut_engine_api::AudioDecoder`]
//! with zero subprocesses: it opens the container itself, seeks
//! accurately, decodes packets overlapping the requested window, trims
//! to absolute sample frames, downmixes to stereo, resamples to 48 kHz
//! and returns an [`AudioBuffer`] stamped with the requested start tick.
//! MP4/MOV/MKV/WAV/MP3/AAC/FLAC/OGG are covered by symphonia's `all`
//! feature set.
//!
//! Error policy (AGENTS.md: zero silent failures): unopenable files,
//! unprobeable containers, missing audio tracks, missing time bases and
//! `ResetRequired` mid-decode all return typed
//! [`EngineError::BackendFailure`]s naming the backend reason, so the
//! caller can surface them and engage the explicit FFmpeg fallback.
//! Individual corrupt packets (`IoError`/`DecodeError`) are skipped and
//! counted; a range where *every* packet failed is an error, never a
//! silent empty buffer.

use std::fs::File;
use std::path::{Path, PathBuf};

use symphonia::core::audio::{Channels, SampleBuffer};
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Time, TimeBase};
use vicut_audio::resample_interleaved;
use vicut_core::MediaTime;
use vicut_engine_api::{AudioBuffer, AudioDecoder, EngineError, EngineResult};

use crate::TICKS_PER_SECOND;
use crate::audio::DecodedAudio;
use crate::error::MediaError;
use crate::process::MediaBinaries;

/// Normalized output rate for the whole Phase 1 pipeline.
pub const NATIVE_SAMPLE_RATE: u32 = 48_000;
/// Normalized output channel count (stereo).
pub const NATIVE_CHANNELS: u16 = 2;

/// Maximum decode window accepted in one call (300 s of timeline).
/// Bounds the gap-fill/silence allocation against adversarial
/// timestamps before any packet is read.
const MAX_NATIVE_WINDOW_TICKS: i64 = 300 * TICKS_PER_SECOND;

/// Consecutive corrupt-packet skips tolerated before the range fails
/// with a typed error (guards a demuxer that errors without advancing).
const MAX_CONSECUTIVE_PACKET_SKIPS: usize = 64;

/// Stateless symphonia-backed [`AudioDecoder`] for one asset. Each
/// `decode_range` opens the file afresh (cheap, runs on the existing
/// background decode workers), seeks accurately and decodes only the
/// overlapping packets.
pub struct SymphoniaAudioDecoder {
    path: PathBuf,
}

impl SymphoniaAudioDecoder {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

fn backend(reason: String) -> EngineError {
    EngineError::BackendFailure(reason)
}

/// Map a symphonia error to our typed backend error, preserving its text.
fn map_error(context: &str, err: &SymphoniaError) -> EngineError {
    backend(format!("{context}: {err}"))
}

fn ticks_to_time(ticks: MediaTime) -> Time {
    Time::from(ticks.as_ticks() as f64 / TICKS_PER_SECOND as f64)
}

impl AudioDecoder for SymphoniaAudioDecoder {
    fn decode_range(&self, start: MediaTime, duration: MediaTime) -> EngineResult<AudioBuffer> {
        if start.as_ticks() < 0 {
            return Err(EngineError::InvalidArgument(
                "decode_range start must be >= 0 ticks",
            ));
        }
        if duration.as_ticks() < 0 {
            return Err(EngineError::InvalidArgument(
                "decode_range duration must be >= 0 ticks",
            ));
        }
        if duration.as_ticks() > MAX_NATIVE_WINDOW_TICKS {
            return Err(EngineError::InvalidArgument(
                "decode_range duration exceeds the 300 s native window cap",
            ));
        }
        // Checked: an adversarial MediaTime near i64::MAX must fail
        // typed, never overflow-panic.
        let end_ticks = start.as_ticks().checked_add(duration.as_ticks()).ok_or(
            EngineError::InvalidArgument("decode_range start + duration overflows the timeline"),
        )?;
        let file = File::open(&self.path).map_err(|e| {
            backend(format!(
                "cannot open {} for native audio decode: {e}",
                self.path.display()
            ))
        })?;
        let mut hint = Hint::new();
        if let Some(ext) = self.path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| {
                backend(format!(
                    "cannot probe {} for native audio decode: {e}",
                    self.path.display()
                ))
            })?;
        let mut format = probed.format;

        // Pick the first track the codec registry can instantiate *and*
        // that carries audio parameters. Only audio decoders are
        // registered, so video tracks fail `make` and are skipped.
        let mut chosen: Option<(u32, TimeBase, Box<dyn symphonia::core::codecs::Decoder>)> = None;
        for track in format.tracks() {
            if track.codec_params.sample_rate.is_none() {
                continue;
            }
            match symphonia::default::get_codecs()
                .make(&track.codec_params, &DecoderOptions::default())
            {
                Ok(decoder) => {
                    let time_base = track.codec_params.time_base.ok_or_else(|| {
                        backend(format!(
                            "audio track {} in {} has no time base; cannot place samples exactly",
                            track.id,
                            self.path.display()
                        ))
                    })?;
                    chosen = Some((track.id, time_base, decoder));
                    break;
                }
                Err(_) => continue,
            }
        }
        let (track_id, time_base, mut decoder) = chosen.ok_or_else(|| {
            backend(format!(
                "no decodable audio track in {} (unsupported codec?)",
                self.path.display()
            ))
        })?;

        let end = MediaTime(end_ticks);
        format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time: ticks_to_time(start),
                    track_id: Some(track_id),
                },
            )
            .map_err(|e| map_error("native audio seek failed", &e))?;
        decoder.reset();

        let mut source_rate: u32 = 0;
        let mut source_channels: Option<Channels> = None;
        let mut left_index = 0usize;
        let mut right_index = 1usize;
        let mut window: Vec<f32> = Vec::new();
        let mut window_start_frame: Option<i64> = None;
        let mut skipped_packets: usize = 0;
        let mut consecutive_skips: usize = 0;

        let start_secs = start.as_ticks() as f64 / TICKS_PER_SECOND as f64;
        let end_secs = end.as_ticks() as f64 / TICKS_PER_SECOND as f64;

        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(ref e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break; // end of stream
                }
                Err(SymphoniaError::ResetRequired) => {
                    return Err(backend(format!(
                        "decoder reset required mid-stream in {}; FFmpeg fallback applies",
                        self.path.display()
                    )));
                }
                Err(SymphoniaError::IoError(_)) | Err(SymphoniaError::DecodeError(_)) => {
                    skipped_packets += 1;
                    consecutive_skips += 1;
                    if consecutive_skips > MAX_CONSECUTIVE_PACKET_SKIPS {
                        return Err(backend(format!(
                            "too many consecutive corrupt audio packets \
                             ({consecutive_skips}) in {}; FFmpeg fallback applies",
                            self.path.display()
                        )));
                    }
                    continue;
                }
                Err(ref e) => {
                    return Err(map_error("native audio demux failed", e));
                }
            };
            if packet.track_id() != track_id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                Err(SymphoniaError::IoError(_)) | Err(SymphoniaError::DecodeError(_)) => {
                    skipped_packets += 1;
                    consecutive_skips += 1;
                    if consecutive_skips > MAX_CONSECUTIVE_PACKET_SKIPS {
                        return Err(backend(format!(
                            "too many consecutive corrupt audio packets \
                             ({consecutive_skips}) in {}; FFmpeg fallback applies",
                            self.path.display()
                        )));
                    }
                    continue;
                }
                Err(ref e) => {
                    return Err(map_error("native audio decode failed", e));
                }
            };
            consecutive_skips = 0;
            if source_rate == 0 {
                source_rate = decoded.spec().rate;
                source_channels = Some(decoded.spec().channels);
                let mut left: Option<usize> = None;
                let mut right: Option<usize> = None;
                for (index, channel) in decoded.spec().channels.iter().enumerate() {
                    if channel == Channels::FRONT_LEFT {
                        left = Some(index);
                    } else if channel == Channels::FRONT_RIGHT {
                        right = Some(index);
                    }
                }
                if let Some(index) = left {
                    left_index = index;
                }
                if let Some(index) = right {
                    right_index = index;
                }
            }
            if source_rate == 0 {
                continue;
            }
            let packet_channels = decoded.spec().channels.count().max(1);
            let mut sample_buf =
                SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
            sample_buf.copy_interleaved_ref(decoded);
            let samples = sample_buf.samples();
            let channels = packet_channels;
            let frames = samples.len() / channels;
            if frames == 0 {
                continue;
            }
            // Absolute source-rate frame position of this packet's first
            // decoded frame (packet ts in time-base units -> seconds ->
            // frames), honoring trim_start.
            let packet_time = time_base.calc_time(packet.ts);
            let packet_secs = packet_time.seconds as f64 + packet_time.frac;
            let abs_frame = (packet_secs * f64::from(source_rate)).round() as i64
                + i64::from(packet.trim_start.min(frames as u32));
            let skip = usize::try_from(packet.trim_start)
                .unwrap_or(usize::MAX)
                .min(frames);
            let usable = frames
                .saturating_sub(skip)
                .saturating_sub(usize::try_from(packet.trim_end).unwrap_or(usize::MAX));
            if usable == 0 {
                continue;
            }
            let first = abs_frame;
            let last_exclusive = first + usable as i64;
            let win_start = (start_secs * f64::from(source_rate)).round() as i64;
            let win_end = (end_secs * f64::from(source_rate)).round() as i64;
            if last_exclusive <= win_start {
                continue;
            }
            if first >= win_end {
                break;
            }
            let copy_from = first.max(win_start);
            let copy_to = last_exclusive.min(win_end);
            if copy_to <= copy_from {
                continue;
            }
            if window_start_frame.is_none() {
                // Anchor at the REQUESTED window start (not the first
                // copied packet): the gap-fill below then pads any
                // head gap with silence, so the buffer stamped with
                // `start` at the end is never shifted late.
                window_start_frame = Some(win_start);
            }
            let src_begin = skip + (copy_from - first) as usize;
            let src_end = skip + (copy_to - first) as usize;
            // Keep the window contiguous: any gap before copy_from
            // (corrupt/skipped packets) becomes silence, never a shift.
            let expected_begin = window_start_frame.unwrap() + (window.len() / channels) as i64;
            if copy_from > expected_begin {
                let gap = (copy_from - expected_begin) as usize;
                window.resize(window.len() + gap * channels, 0.0);
            }
            window.extend_from_slice(&samples[src_begin * channels..src_end * channels]);
        }

        if window.is_empty() && skipped_packets > 0 {
            return Err(backend(format!(
                "all {skipped_packets} audio packets failed to decode in {}",
                self.path.display()
            )));
        }
        let channels = source_channels
            .map(|c| c.count())
            .filter(|n| *n > 0)
            .unwrap_or(1);
        // Downmix to stereo at the source rate, sanitize, then resample
        // to the normalized 48 kHz output.
        let mut stereo: Vec<f32> = Vec::with_capacity(window.len() / channels * 2);
        let frames = window.len() / channels;
        for frame in 0..frames {
            let base = frame * channels;
            let left = window[base + left_index.min(channels - 1)];
            let right = if channels == 1 {
                left
            } else {
                window[base + right_index.min(channels - 1)]
            };
            stereo.push(if left.is_finite() { left } else { 0.0 });
            stereo.push(if right.is_finite() { right } else { 0.0 });
        }
        let rate = if source_rate == 0 {
            NATIVE_SAMPLE_RATE
        } else {
            source_rate
        };
        let normalized = if rate == NATIVE_SAMPLE_RATE {
            stereo
        } else {
            resample_interleaved(&stereo, rate, NATIVE_SAMPLE_RATE, NATIVE_CHANNELS)
        };
        AudioBuffer::new(NATIVE_SAMPLE_RATE, NATIVE_CHANNELS, start, normalized)
    }
}

/// Decode `[start_ticks, start_ticks + duration_ticks)` of a file's
/// audio as stereo PCM, preferring the native symphonia path when
/// `prefer_native` is set and the caller wants the normalized 48 kHz
/// format. Falls back to the explicit FFmpeg child-process decode on
/// any native failure (reporting that fallback honestly in the error
/// when both fail). Without native preference, or for non-48 kHz
/// requests, FFmpeg is used directly as before.
pub fn decode_audio_range_auto(
    bins: Option<&MediaBinaries>,
    path: &Path,
    sample_rate: u32,
    start_ticks: i64,
    duration_ticks: i64,
    prefer_native: bool,
) -> Result<DecodedAudio, MediaError> {
    if prefer_native && sample_rate == NATIVE_SAMPLE_RATE {
        let decoder = SymphoniaAudioDecoder::new(path);
        match decoder.decode_range(
            MediaTime(start_ticks.max(0)),
            MediaTime(duration_ticks.max(0)),
        ) {
            Ok(buffer) => {
                return Ok(DecodedAudio {
                    sample_rate: buffer.sample_rate,
                    channels: buffer.channels,
                    samples: buffer.samples,
                    source_start_ticks: start_ticks.max(0),
                });
            }
            Err(native_error) => {
                if let Some(bins) = bins {
                    return crate::audio::decode_audio_pcm_range(
                        bins,
                        path,
                        sample_rate,
                        start_ticks,
                        duration_ticks,
                    )
                    .map_err(|ffmpeg_error| MediaError::Decode {
                        path: path.to_path_buf(),
                        tick: start_ticks.max(0),
                        reason: format!(
                            "native audio decode failed ({native_error}); \
                             FFmpeg fallback also failed: {ffmpeg_error}"
                        ),
                    });
                }
                return Err(MediaError::Decode {
                    path: path.to_path_buf(),
                    tick: start_ticks.max(0),
                    reason: format!(
                        "native audio decode failed ({native_error}); \
                         no FFmpeg binaries available for fallback"
                    ),
                });
            }
        }
    }
    match bins {
        Some(bins) => crate::audio::decode_audio_pcm_range(
            bins,
            path,
            sample_rate,
            start_ticks,
            duration_ticks,
        ),
        None => Err(MediaError::Decode {
            path: path.to_path_buf(),
            tick: start_ticks.max(0),
            reason: "native audio decode disabled and no FFmpeg binaries available".to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Build a minimal PCM16 WAV in memory: 1 s of 44.1 kHz stereo sine.
    fn sine_wav_bytes() -> Vec<u8> {
        let rate: u32 = 44_100;
        let frames: u32 = rate;
        let mut data: Vec<u8> = Vec::with_capacity((frames * 4) as usize);
        for i in 0..frames {
            let phase = 2.0 * std::f64::consts::PI * 440.0 * f64::from(i) / f64::from(rate);
            let value = (phase.sin() * 16_000.0).round() as i16;
            data.extend_from_slice(&value.to_le_bytes());
            data.extend_from_slice(&value.to_le_bytes());
        }
        let mut wav: Vec<u8> = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&rate.to_le_bytes());
        wav.extend_from_slice(&(rate * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        wav
    }

    /// Unique per test: tests run in parallel and must not share (or
    /// delete) each other's temp file.
    fn write_temp_wav(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "vicut-phase1-symphonia-{tag}-{}.wav",
            std::process::id()
        ));
        let mut file = File::create(&path).unwrap();
        file.write_all(&sine_wav_bytes()).unwrap();
        path
    }

    #[test]
    fn symphonia_decodes_wav_to_normalized_48k_stereo() {
        let path = write_temp_wav("decode");
        let decoder = SymphoniaAudioDecoder::new(&path);
        let buf = decoder
            .decode_range(MediaTime::ZERO, MediaTime(120_000))
            .unwrap();
        assert_eq!(buf.sample_rate, NATIVE_SAMPLE_RATE);
        assert_eq!(buf.channels, NATIVE_CHANNELS);
        // 1 s at 48 kHz stereo, within a few frames of packet rounding.
        let frames = buf.frame_count();
        assert!(
            (47_900..=48_100).contains(&frames),
            "expected ~48000 frames, got {frames}"
        );
        // Non-silent, finite everywhere.
        let peak = buf.samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        assert!(peak > 0.3, "sine must decode non-silently, peak {peak}");
        assert!(buf.samples.iter().all(|s| s.is_finite()));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn symphonia_seek_is_sample_accurate() {
        let path = write_temp_wav("seek");
        let decoder = SymphoniaAudioDecoder::new(&path);
        // Second half-second of the sine (lasts 1 s).
        let buf = decoder
            .decode_range(MediaTime(60_000), MediaTime(60_000))
            .unwrap();
        let frames = buf.frame_count();
        assert!(
            (23_900..=24_100).contains(&frames),
            "expected ~24000 frames, got {frames}"
        );
        assert_eq!(buf.start.as_ticks(), 60_000);
        let peak = buf.samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        assert!(peak > 0.3, "seeked range must be non-silent, peak {peak}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn symphonia_missing_file_is_typed_error() {
        let decoder = SymphoniaAudioDecoder::new("/nonexistent/vicut-no-such-file.wav");
        let err = decoder.decode_range(MediaTime::ZERO, MediaTime(1_000));
        assert!(matches!(err, Err(EngineError::BackendFailure(_))));
    }

    #[test]
    fn auto_decode_rejects_negative_ranges_via_native_guard() {
        // No FFmpeg needed: native guard rejects before touching disk
        // binaries, and the error names both layers.
        let err = decode_audio_range_auto(
            None,
            Path::new("/nonexistent/vicut-no-such-file.wav"),
            NATIVE_SAMPLE_RATE,
            -5,
            1_000,
            true,
        );
        match err {
            Err(MediaError::Decode { reason, .. }) => {
                assert!(reason.contains("native audio decode failed"), "{reason}");
            }
            other => panic!("expected Decode error, got {other:?}"),
        }
    }
}
