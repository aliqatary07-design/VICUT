//! Timeline waveforms: downmixed mono PCM reduced to per-bucket peaks.

use std::path::Path;

use crate::error::MediaError;
use crate::process::{MediaBinaries, os_args, push_path};
use crate::ticks_to_seconds;

/// Sample rate the waveform decoder downsamples to. Peaks are computed
/// from this stream, so the rate only needs to resolve the requested
/// bucket count, not studio fidelity.
pub const WAVEFORM_SAMPLE_RATE: u32 = 8_000;

/// Reduce mono samples to `buckets` peak amplitudes (max abs per bucket,
/// in `0.0..=1.0` for normalized input). Pure function — unit-testable
/// without ffmpeg. Empty input yields `buckets` zeroes; `buckets == 0`
/// yields an empty vector.
pub fn peaks_from_pcm(samples: &[f32], buckets: usize) -> Vec<f32> {
    if buckets == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![0.0; buckets];
    }
    let n = samples.len();
    (0..buckets)
        .map(|i| {
            let start = i * n / buckets;
            let end = (((i + 1) * n / buckets).max(start + 1)).min(n);
            samples[start..end].iter().fold(0.0f32, |peak, &s| {
                peak.max(if s.is_finite() { s.abs() } else { 0.0 })
            })
        })
        .collect()
}

/// Decode a media file's audio to mono PCM at [`WAVEFORM_SAMPLE_RATE`] and
/// reduce it to `buckets` peaks. `duration_ticks` optionally caps how much
/// audio is decoded (pass the probed duration to avoid scanning trailing
/// silence/metadata). Files without an audio stream surface ffmpeg's
/// failure as [`MediaError::CommandFailed`].
pub fn waveform_peaks(
    binaries: &MediaBinaries,
    path: &Path,
    buckets: usize,
    duration_ticks: Option<i64>,
) -> Result<Vec<f32>, MediaError> {
    if buckets == 0 {
        return Ok(Vec::new());
    }
    let rate = WAVEFORM_SAMPLE_RATE.to_string();
    let mut args = os_args(&["-nostdin", "-v", "error", "-threads", "2", "-i"]);
    push_path(&mut args, path);
    if let Some(ticks) = duration_ticks {
        let seconds = format!("{:.6}", ticks_to_seconds(ticks.max(0)));
        args.extend(os_args(&["-t", &seconds]));
    }
    args.extend(os_args(&[
        "-vn", "-ac", "1", "-ar", &rate, "-f", "f32le", "pipe:1",
    ]));
    let bytes = binaries.ffmpeg_stdout(&args)?;
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    Ok(peaks_from_pcm(&samples, buckets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_bucket_max_abs() {
        let samples = [0.1f32, -0.5, 0.2, 0.9, -0.1, 0.3];
        assert_eq!(peaks_from_pcm(&samples, 3), vec![0.5, 0.9, 0.3]);
        assert_eq!(peaks_from_pcm(&samples, 1), vec![0.9]);
        assert!(peaks_from_pcm(&samples, 0).is_empty());
    }

    #[test]
    fn peaks_empty_input_is_zeroes() {
        assert_eq!(peaks_from_pcm(&[], 4), vec![0.0; 4]);
    }

    #[test]
    fn peaks_more_buckets_than_samples() {
        let peaks = peaks_from_pcm(&[0.25, -0.75], 4);
        assert_eq!(peaks.len(), 4);
        assert!(peaks.contains(&0.75));
        assert!(peaks.contains(&0.25));
    }

    /// Integration: waveform of the generated sine clip must be loud.
    /// Skipped when no ffmpeg is available on this machine.
    #[test]
    fn waveform_of_generated_tone_is_loud() {
        let Some((binaries, path)) = crate::probe::tests::generated_fixture("waveform") else {
            return;
        };
        let peaks = waveform_peaks(&binaries, &path, 16, None).unwrap();
        assert_eq!(peaks.len(), 16);
        let max = peaks.iter().copied().fold(0.0f32, f32::max);
        assert!(max > 0.05, "440Hz sine should peak loudly, got {max}");
        assert!(peaks.iter().all(|p| (0.0..=1.5).contains(p)));
        let _ = std::fs::remove_file(&path);
    }
}
