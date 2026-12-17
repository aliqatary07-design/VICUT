//! Real-time-safe audio DSP primitives for Phase 4 (`vicut-audio`).
//!
//! All processors operate in-place on interleaved stereo `f32` buffers with
//! **zero heap allocations, zero locks, and zero I/O** so they can run safely
//! inside the `cpal` audio callback or offline mixdown.

use std::f32::consts::PI;

/// Convert decibels to linear amplitude.
#[inline]
#[must_use]
pub fn db_to_linear(db: f32) -> f32 {
    if db <= -120.0 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

/// Convert linear amplitude to decibels (floored at `-120.0` dBFS).
#[inline]
#[must_use]
pub fn linear_to_db(linear: f32) -> f32 {
    let abs = linear.abs();
    if abs <= 1e-6 {
        -120.0
    } else {
        20.0 * abs.log10()
    }
}

/// Fade curve shape for clip boundaries and crossfades.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeCurve {
    Linear,
    EqualPower,
}

/// Apply a fade-in (`fade_in = true`) or fade-out (`fade_in = false`) in-place
/// over an interleaved stereo slice.
pub fn apply_fade_stereo(samples: &mut [f32], curve: FadeCurve, fade_in: bool) {
    let frames = samples.len() / 2;
    if frames == 0 {
        return;
    }
    let denom = (frames.saturating_sub(1)).max(1) as f32;
    for i in 0..frames {
        let t = (i as f32 / denom).clamp(0.0, 1.0);
        let p = if fade_in { t } else { 1.0 - t };
        let g = match curve {
            FadeCurve::Linear => p,
            FadeCurve::EqualPower => (p * (PI * 0.5)).sin(),
        };
        samples[i * 2] *= g;
        samples[i * 2 + 1] *= g;
    }
}

/// Biquad filter topology.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BiquadKind {
    LowShelf,
    Peaking,
    HighShelf,
    HighPass,
}

/// Stereo biquad IIR filter (Direct Form II transposed).
#[derive(Clone, Debug)]
pub struct StereoBiquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl StereoBiquad {
    /// Identity passthrough biquad.
    #[must_use]
    pub fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    /// Design a stereo biquad from Audio EQ Cookbook parameters.
    #[must_use]
    pub fn design(kind: BiquadKind, sample_rate: f32, freq_hz: f32, q: f32, gain_db: f32) -> Self {
        let sr = sample_rate.max(8000.0);
        let f0 = freq_hz.clamp(20.0, sr * 0.45);
        let q = q.clamp(0.1, 18.0);
        let w0 = 2.0 * PI * f0 / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let a = 10.0_f32.powf(gain_db.clamp(-24.0, 24.0) / 40.0);

        let (b0, b1, b2, a0, a1, a2) = match kind {
            BiquadKind::Peaking => {
                let alpha = sin_w0 / (2.0 * q);
                (
                    1.0 + alpha * a,
                    -2.0 * cos_w0,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos_w0,
                    1.0 - alpha / a,
                )
            }
            BiquadKind::LowShelf => {
                let alpha = sin_w0 / 2.0 * ((a + 1.0 / a) * (1.0 / q - 1.0) + 2.0).max(0.0).sqrt();
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0),
                    a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0),
                    (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            BiquadKind::HighShelf => {
                let alpha = sin_w0 / 2.0 * ((a + 1.0 / a) * (1.0 / q - 1.0) + 2.0).max(0.0).sqrt();
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0),
                    a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha),
                    (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos_w0),
                    (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha,
                )
            }
            BiquadKind::HighPass => {
                let alpha = sin_w0 / (2.0 * q);
                (
                    (1.0 + cos_w0) * 0.5,
                    -(1.0 + cos_w0),
                    (1.0 + cos_w0) * 0.5,
                    1.0 + alpha,
                    -2.0 * cos_w0,
                    1.0 - alpha,
                )
            }
        };

        let inv_a0 = 1.0 / a0;
        Self {
            b0: b0 * inv_a0,
            b1: b1 * inv_a0,
            b2: b2 * inv_a0,
            a1: a1 * inv_a0,
            a2: a2 * inv_a0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    /// Process one stereo frame `(l, r)`.
    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        let out_l = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * out_l;

        let out_r = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * out_r;

        (out_l, out_r)
    }

    /// Process interleaved stereo samples in-place.
    pub fn process_stereo(&mut self, samples: &mut [f32]) {
        for frame in samples.chunks_exact_mut(2) {
            let (l, r) = self.process_frame(frame[0], frame[1]);
            frame[0] = l;
            frame[1] = r;
        }
    }
}

/// 3-band track EQ (100 Hz Low Shelf, 1 kHz Mid Peaking, 8 kHz High Shelf).
#[derive(Clone, Debug)]
pub struct ThreeBandEq {
    low: StereoBiquad,
    mid: StereoBiquad,
    high: StereoBiquad,
    sample_rate: f32,
}

impl ThreeBandEq {
    /// Construct a flat 3-band EQ at `sample_rate`.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            low: StereoBiquad::identity(),
            mid: StereoBiquad::identity(),
            high: StereoBiquad::identity(),
            sample_rate: sample_rate.max(8000.0),
        }
    }

    /// Update band gains in dB (`-18.0..=18.0`).
    pub fn set_gains(&mut self, low_db: f32, mid_db: f32, high_db: f32) {
        self.low = if low_db.abs() < 1e-3 {
            StereoBiquad::identity()
        } else {
            StereoBiquad::design(BiquadKind::LowShelf, self.sample_rate, 100.0, 0.707, low_db)
        };
        self.mid = if mid_db.abs() < 1e-3 {
            StereoBiquad::identity()
        } else {
            StereoBiquad::design(BiquadKind::Peaking, self.sample_rate, 1000.0, 1.0, mid_db)
        };
        self.high = if high_db.abs() < 1e-3 {
            StereoBiquad::identity()
        } else {
            StereoBiquad::design(
                BiquadKind::HighShelf,
                self.sample_rate,
                8000.0,
                0.707,
                high_db,
            )
        };
    }

    /// Process interleaved stereo samples in-place.
    pub fn process_stereo(&mut self, samples: &mut [f32]) {
        self.low.process_stereo(samples);
        self.mid.process_stereo(samples);
        self.high.process_stereo(samples);
    }
}

/// Parameters for the track compressor + noise gate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicsParams {
    pub gate_threshold_db: f32,
    pub gate_enabled: bool,
    pub comp_threshold_db: f32,
    pub comp_ratio: f32,
    pub comp_makeup_db: f32,
    pub comp_enabled: bool,
    pub attack_ms: f32,
    pub release_ms: f32,
}

impl Default for DynamicsParams {
    fn default() -> Self {
        Self {
            gate_threshold_db: -50.0,
            gate_enabled: false,
            comp_threshold_db: -18.0,
            comp_ratio: 3.0,
            comp_makeup_db: 0.0,
            comp_enabled: false,
            attack_ms: 10.0,
            release_ms: 120.0,
        }
    }
}

/// Combined stereo noise gate + peak/RMS compressor.
#[derive(Clone, Debug)]
pub struct DynamicsProcessor {
    params: DynamicsParams,
    attack_coeff: f32,
    release_coeff: f32,
    env: f32,
}

impl DynamicsProcessor {
    #[must_use]
    pub fn new(sample_rate: f32, params: DynamicsParams) -> Self {
        let sr = sample_rate.max(8000.0);
        let attack_coeff = (-1.0 / (params.attack_ms.max(0.5) * 0.001 * sr)).exp();
        let release_coeff = (-1.0 / (params.release_ms.max(5.0) * 0.001 * sr)).exp();
        Self {
            params,
            attack_coeff,
            release_coeff,
            env: 0.0,
        }
    }

    /// Process interleaved stereo samples in-place.
    pub fn process_stereo(&mut self, samples: &mut [f32]) {
        if !self.params.gate_enabled && !self.params.comp_enabled {
            return;
        }
        let ratio = self.params.comp_ratio.clamp(1.0, 20.0);
        let makeup = db_to_linear(self.params.comp_makeup_db.clamp(-24.0, 24.0));

        for frame in samples.chunks_exact_mut(2) {
            let level = frame[0].abs().max(frame[1].abs());
            let coeff = if level > self.env {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.env = coeff * self.env + (1.0 - coeff) * level;
            let level_db = linear_to_db(self.env);

            let mut gain = 1.0_f32;
            if self.params.gate_enabled && level_db < self.params.gate_threshold_db {
                // Smooth downward expansion below gate threshold.
                let under = self.params.gate_threshold_db - level_db;
                gain *= db_to_linear((-under * 2.0).max(-80.0));
            }
            if self.params.comp_enabled && level_db > self.params.comp_threshold_db {
                let over = level_db - self.params.comp_threshold_db;
                let reduced = over * (1.0 - 1.0 / ratio);
                gain *= db_to_linear(-reduced) * makeup;
            } else if self.params.comp_enabled {
                gain *= makeup;
            }

            frame[0] *= gain;
            frame[1] *= gain;
        }
    }
}

/// Sidechain auto-ducking processor (e.g. voice-over ducking music bed).
#[derive(Clone, Debug)]
pub struct DuckingProcessor {
    threshold_db: f32,
    duck_gain: f32,
    attack_coeff: f32,
    release_coeff: f32,
    env: f32,
    current_gain: f32,
}

impl DuckingProcessor {
    #[must_use]
    pub fn new(sample_rate: f32, threshold_db: f32, duck_db: f32) -> Self {
        let sr = sample_rate.max(8000.0);
        Self {
            threshold_db,
            duck_gain: db_to_linear(-duck_db.abs().min(36.0)),
            attack_coeff: (-1.0 / (0.015 * sr)).exp(),
            release_coeff: (-1.0 / (0.250 * sr)).exp(),
            env: 0.0,
            current_gain: 1.0,
        }
    }

    /// Duck `target` stereo samples using `sidechain` stereo samples of equal length.
    pub fn process_stereo(&mut self, target: &mut [f32], sidechain: &[f32]) {
        for (tgt, sc) in target.chunks_exact_mut(2).zip(sidechain.chunks_exact(2)) {
            let level = sc[0].abs().max(sc[1].abs());
            let env_coeff = if level > self.env {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.env = env_coeff * self.env + (1.0 - env_coeff) * level;
            let wanted = if linear_to_db(self.env) > self.threshold_db {
                self.duck_gain
            } else {
                1.0
            };
            let g_coeff = if wanted < self.current_gain {
                self.attack_coeff
            } else {
                self.release_coeff
            };
            self.current_gain = g_coeff * self.current_gain + (1.0 - g_coeff) * wanted;
            tgt[0] *= self.current_gain;
            tgt[1] *= self.current_gain;
        }
    }
}

/// ITU-R BS.1770-4 K-weighted loudness meter (LUFS).
#[derive(Clone, Debug)]
pub struct LufsMeter {
    pre_shelf: StereoBiquad,
    pre_highpass: StereoBiquad,
    sum_sq: f64,
    frames: u64,
}

impl LufsMeter {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            pre_shelf: StereoBiquad::design(
                BiquadKind::HighShelf,
                sample_rate,
                1681.974,
                0.707175,
                4.0,
            ),
            pre_highpass: StereoBiquad::design(
                BiquadKind::HighPass,
                sample_rate,
                38.135,
                0.500327,
                0.0,
            ),
            sum_sq: 0.0,
            frames: 0,
        }
    }

    /// Feed interleaved stereo frames into the integrated loudness accumulator.
    pub fn push_stereo(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(2) {
            let (l1, r1) = self.pre_shelf.process_frame(frame[0], frame[1]);
            let (l2, r2) = self.pre_highpass.process_frame(l1, r1);
            self.sum_sq += (l2 as f64) * (l2 as f64) + (r2 as f64) * (r2 as f64);
            self.frames += 1;
        }
    }

    /// Integrated loudness in LUFS (`-120.0` when silent).
    #[must_use]
    pub fn integrated_lufs(&self) -> f32 {
        if self.frames == 0 || self.sum_sq <= 1e-12 {
            return -120.0;
        }
        // Stereo sum of channel mean-squares (channel weight = 1.0 for L/R).
        let mean_sq = self.sum_sq / (self.frames as f64);
        (-0.691 + 10.0 * mean_sq.log10()) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_in_and_out_hit_endpoints() {
        let mut buf = vec![1.0_f32; 10]; // 5 stereo frames
        apply_fade_stereo(&mut buf, FadeCurve::Linear, true);
        assert_eq!(buf[0], 0.0);
        assert!((buf[8] - 1.0).abs() < 1e-5);

        let mut buf2 = vec![1.0_f32; 10];
        apply_fade_stereo(&mut buf2, FadeCurve::EqualPower, false);
        assert!((buf2[0] - 1.0).abs() < 1e-5);
        assert!(buf2[8].abs() < 1e-5);
    }

    #[test]
    fn three_band_eq_boosts_low_frequency() {
        let sr = 48_000.0;
        let mut eq = ThreeBandEq::new(sr);
        eq.set_gains(6.0, 0.0, 0.0);
        let mut buf = Vec::with_capacity(4800 * 2);
        for i in 0..4800 {
            let s = (2.0 * PI * 60.0 * (i as f32) / sr).sin() * 0.2;
            buf.push(s);
            buf.push(s);
        }
        let rms_before: f32 = (buf.iter().skip(4800).map(|x| x * x).sum::<f32>() / 4800.0).sqrt();
        eq.process_stereo(&mut buf);
        let rms_after: f32 = (buf.iter().skip(4800).map(|x| x * x).sum::<f32>() / 4800.0).sqrt();
        assert!(
            rms_after > rms_before * 1.5,
            "before={rms_before} after={rms_after}"
        );
    }

    #[test]
    fn compressor_attenuates_above_threshold() {
        let sr = 48_000.0;
        let mut comp = DynamicsProcessor::new(
            sr,
            DynamicsParams {
                comp_enabled: true,
                comp_threshold_db: -20.0,
                comp_ratio: 4.0,
                attack_ms: 2.0,
                release_ms: 50.0,
                ..Default::default()
            },
        );
        let mut buf = vec![0.8_f32; 4800 * 2];
        comp.process_stereo(&mut buf);
        let tail = buf[buf.len() - 1];
        assert!(tail < 0.4, "expected compression, got {tail}");
    }

    #[test]
    fn ducking_attenuates_target_when_sidechain_is_loud() {
        let sr = 48_000.0;
        let mut ducker = DuckingProcessor::new(sr, -24.0, 12.0);
        let mut target = vec![0.5_f32; 4800 * 2];
        let sidechain = vec![0.6_f32; 4800 * 2];
        ducker.process_stereo(&mut target, &sidechain);
        let tail = target[target.len() - 1];
        assert!(tail < 0.2, "expected ducking, got {tail}");
    }

    #[test]
    fn lufs_meter_measures_sine_within_tolerance() {
        let sr = 48_000.0;
        let mut meter = LufsMeter::new(sr);
        let amp = db_to_linear(-14.0);
        let mut buf = Vec::with_capacity(48_000 * 2);
        for i in 0..48_000 {
            let s = (2.0 * PI * 997.0 * (i as f32) / sr).sin() * amp;
            buf.push(s);
            buf.push(s);
        }
        meter.push_stereo(&buf);
        let lufs = meter.integrated_lufs();
        // Stereo 997 Hz sine at -14 dBFS peak/ch has RMS -17 dBFS/ch -> ~ -14.0 LUFS.
        assert!((lufs - (-14.0)).abs() < 0.5, "got {lufs} LUFS");
    }
}
