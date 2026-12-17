//! `vicut-audio` — V2 real-time audio crate.
//!
//! Phase 0 ships the two primitives every later phase builds on:
//! - [`MasterClock`]: the authoritative A/V clock. Played hardware sample
//!   frames are the single source of truth; timeline position is *derived*
//!   from the sample count, never from a free-running wall clock, so drift
//!   stays bounded by construction (`< 8 ms` gate from Phase 1 on).
//! - [`linear_gain`]: click-free linear gain ramps for fades/volume moves.
//!
//! Phase 1 adds the real-time engine behind these primitives:
//! - [`resample_interleaved`]: linear-interpolation rate conversion used to
//!   normalize every source to the device rate (48 kHz stereo expected).
//! - [`SmoothedGain`] / [`AudioEngineCore`]: the callback-side DSP. The core
//!   owns the ring-buffer consumer, slews gain click-freely, fades to
//!   silence on underrun instead of clicking, and advances the
//!   [`MasterClock`] by exactly the frames rendered — silence included —
//!   so position is always derived from absolute played samples.
//! - [`CpalAudioEngine`]: the `cpal` output stream. Its callback contains
//!   **no allocation, no locks, no I/O** — only ring-buffer pops, gain
//!   math and one atomic clock advance. The only mutex in the crate sits on
//!   the control-side producer (the editor thread pushing samples); the
//!   callback path is lock-free (SPSC ring buffer).
//!
//! The DSP graph (EQ, compressor, gate, ducking, LUFS) lands in Phase 4
//! behind the same core. The clock above is a single `AtomicU64`
//! read/written with relaxed ordering.

use std::sync::atomic::{AtomicU64, Ordering};

use vicut_core::{MediaTime, TICKS_PER_SECOND};
use vicut_engine_api::{EngineError, EngineResult};

pub mod dsp;

/// Convert a played sample-frame count to timeline ticks at `sample_rate`,
/// rounded to the nearest tick. Positions must be derived from absolute
/// sample counts through this function — summing per-block rounded
/// durations drifts. `sample_rate == 0` yields [`MediaTime::ZERO`]
/// (guarded by [`MasterClock::new`], which rejects 0). Absurd counts
/// saturate at `i64::MAX` ticks instead of overflowing.
#[must_use]
pub fn samples_to_ticks(samples: u64, sample_rate: u32) -> MediaTime {
    if sample_rate == 0 {
        return MediaTime::ZERO;
    }
    let ticks = (i128::from(samples) * i128::from(TICKS_PER_SECOND) + i128::from(sample_rate / 2))
        / i128::from(sample_rate);
    MediaTime(i64::try_from(ticks).unwrap_or(i64::MAX))
}

/// Linear gain ramp `from -> to` across `total_frames` frames.
/// `frame` is clamped to the ramp; `total_frames == 0` returns `to`.
/// Non-finite gains fail safe to silence (`0.0`) rather than poisoning
/// downstream samples with NaN — callers validate user input before
/// reaching this primitive. Math runs in `f64` so frame counts past
/// 2^24 keep full precision.
#[must_use]
pub fn linear_gain(from: f32, to: f32, frame: u64, total_frames: u64) -> f32 {
    if !from.is_finite() || !to.is_finite() {
        return 0.0;
    }
    if total_frames == 0 {
        return to;
    }
    let t = frame.min(total_frames) as f64 / total_frames as f64;
    (f64::from(from) + (f64::from(to) - f64::from(from)) * t) as f32
}

/// Authoritative audio master clock: played sample frames at a fixed
/// output sample rate. Safe to share with the audio callback thread.
#[derive(Debug)]
pub struct MasterClock {
    sample_rate: u32,
    played_samples: AtomicU64,
}

impl MasterClock {
    pub fn new(sample_rate: u32) -> EngineResult<Self> {
        if sample_rate == 0 {
            return Err(EngineError::InvalidArgument("sample_rate must be > 0"));
        }
        Ok(Self {
            sample_rate,
            played_samples: AtomicU64::new(0),
        })
    }

    #[must_use]
    pub fn played_samples(&self) -> u64 {
        self.played_samples.load(Ordering::Relaxed)
    }

    /// Advance the clock by `samples` played frames; returns the new
    /// total, saturating at `u64::MAX` instead of wrapping back to zero.
    pub fn advance(&self, samples: u64) -> u64 {
        match self
            .played_samples
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                Some(current.saturating_add(samples))
            }) {
            Ok(previous) => previous.saturating_add(samples),
            Err(current) => current,
        }
    }

    pub fn reset(&self) {
        self.played_samples.store(0, Ordering::Relaxed);
    }

    /// Current timeline position derived from the played sample count.
    #[must_use]
    pub fn position_ticks(&self) -> MediaTime {
        samples_to_ticks(self.played_samples(), self.sample_rate)
    }
}

// ---------------------------------------------------------------------------
// Phase 1: resampler, smoothed gain, callback core, cpal engine (A04).
// ---------------------------------------------------------------------------

use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use ringbuf::traits::{Consumer as _, Producer as _, Split as _};

/// Interleaved channels the real-time engine renders. The whole Phase 1
/// pipeline (decode → mix → ring → device) is stereo; devices without a
/// stereo f32 configuration are rejected at engine construction.
pub const ENGINE_CHANNELS: u16 = 2;

/// Default per-sample gain slew for click-free fades: full-scale in
/// 256 samples (~5.3 ms at 48 kHz) — fast enough to be inaudible as a
/// lag, slow enough that gain steps never click.
pub const DEFAULT_GAIN_STEP: f32 = 1.0 / 256.0;

/// Sanitize a user gain: non-finite fails safe to silence, finite values
/// clamp to `0.0..=1.0`.
fn sanitize_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Linear-interpolation resampling of interleaved frames, channel by
/// channel (a constant signal stays exactly constant at any rate).
///
/// Input must be finite samples (guaranteed upstream by
/// `vicut_engine_api::AudioBuffer`). `in_rate == out_rate` clones the
/// input. Zero rates or zero channels yield an empty buffer — callers
/// validate rates before reaching this primitive. A trailing partial
/// frame is dropped.
#[must_use]
pub fn resample_interleaved(input: &[f32], in_rate: u32, out_rate: u32, channels: u16) -> Vec<f32> {
    if in_rate == 0 || out_rate == 0 || channels == 0 {
        return Vec::new();
    }
    if in_rate == out_rate {
        return input.to_vec();
    }
    let ch = usize::from(channels);
    let frames_in = input.len() / ch;
    if frames_in == 0 {
        return Vec::new();
    }
    let frames_out_u64 = (frames_in as u64 * u64::from(out_rate)) / u64::from(in_rate);
    let frames_out = usize::try_from(frames_out_u64).unwrap_or(frames_in);
    let mut out = Vec::with_capacity(frames_out * ch);
    let ratio = f64::from(in_rate) / f64::from(out_rate);
    for i in 0..frames_out {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let next = (idx + 1).min(frames_in - 1);
        for c in 0..ch {
            let a = input[idx * ch + c];
            let b = input[next * ch + c];
            out.push(a + (b - a) * frac);
        }
    }
    out
}

/// Per-sample gain slew: the current gain moves toward the target by at
/// most `max_step` per [`next`](Self::next) call, so volume changes and
/// fades never click. Targets clamp to `0.0..=1.0`; non-finite values
/// fail safe to silence or to [`DEFAULT_GAIN_STEP`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmoothedGain {
    current: f32,
    target: f32,
    max_step: f32,
}

impl SmoothedGain {
    pub fn new(current: f32, target: f32, max_step: f32) -> Self {
        let max_step = if max_step.is_finite() && max_step > 0.0 {
            max_step.min(1.0)
        } else {
            DEFAULT_GAIN_STEP
        };
        Self {
            current: sanitize_gain(current),
            target: sanitize_gain(target),
            max_step,
        }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = sanitize_gain(target);
    }

    /// Advance one sample and return the gain to apply to it.
    pub fn next(&mut self) -> f32 {
        let delta = self.target - self.current;
        if delta.abs() <= self.max_step {
            self.current = self.target;
        } else {
            self.current += self.max_step.copysign(delta);
        }
        self.current
    }

    #[must_use]
    pub fn current(&self) -> f32 {
        self.current
    }
}

/// Callback-side audio core: ring-buffer consumer + master clock + gain
/// slew. [`render`](Self::render) is the entire cpal callback body — it
/// allocates nothing, locks nothing and performs no I/O.
///
/// Semantics per rendered block:
/// - A pending flush (set by [`CpalAudioEngine::stop`] on the control
///   thread) discards the ring contents and renders silence for the
///   block; the gain target slews to zero. The flush block does **not**
///   advance the clock — it is pre-content drain, not played timeline,
///   so chunk restarts start at zero offset.
/// - A short ring read is an **underrun**: the remainder is silence, the
///   underrun counter increases, and the gain target slews to zero so
///   the recovery fade-in is click-free. The next full block restores
///   the user gain target.
/// - Otherwise the clock advances by the frames rendered — underrun
///   silence *is* played timeline, so A/V sync derives from absolute
///   sample counts with zero drift by construction. (The flush branch
///   is the single documented exception above.)
pub struct AudioEngineCore {
    consumer: ringbuf::HeapCons<f32>,
    clock: Arc<MasterClock>,
    gain: SmoothedGain,
    gain_bits: Arc<AtomicU32>,
    underruns: Arc<AtomicU64>,
    flush_requested: Arc<AtomicBool>,
}

impl AudioEngineCore {
    pub fn new(
        consumer: ringbuf::HeapCons<f32>,
        clock: Arc<MasterClock>,
        initial_gain: f32,
    ) -> Self {
        Self::with_shared(
            consumer,
            clock,
            initial_gain,
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        )
    }

    pub(crate) fn with_shared(
        consumer: ringbuf::HeapCons<f32>,
        clock: Arc<MasterClock>,
        initial_gain: f32,
        underruns: Arc<AtomicU64>,
        flush_requested: Arc<AtomicBool>,
    ) -> Self {
        let gain = sanitize_gain(initial_gain);
        Self {
            consumer,
            clock,
            gain: SmoothedGain::new(gain, gain, DEFAULT_GAIN_STEP),
            gain_bits: Arc::new(AtomicU32::new(gain.to_bits())),
            underruns,
            flush_requested,
        }
    }

    /// Shared user-gain bits (`f32` bit pattern in an `AtomicU32`) so the
    /// control thread can set gain without touching the callback-owned
    /// core. One relaxed load per block, in the callback.
    pub fn gain_handle(&self) -> Arc<AtomicU32> {
        Arc::clone(&self.gain_bits)
    }

    /// Set the user gain target (sanitized, clamped). Callable from any
    /// thread; takes effect at the next rendered block.
    pub fn set_gain_target(&self, gain: f32) {
        self.gain_bits
            .store(sanitize_gain(gain).to_bits(), Ordering::Relaxed);
    }

    #[must_use]
    pub fn underrun_count(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    /// Current slew value (unit tests observe the underrun fade here).
    #[must_use]
    pub fn gain_current(&self) -> f32 {
        self.gain.current()
    }

    /// Render one device block into `out` (stereo interleaved). This is
    /// the cpal callback body: bounded work, no allocation, no locks.
    pub fn render(&mut self, out: &mut [f32]) {
        if self.flush_requested.swap(false, Ordering::Relaxed) {
            // Flush block: discard stale samples and render silence
            // WITHOUT advancing the master clock. Chunk restarts call
            // stop() (which sets this flag) before pushing the new
            // chunk, so the new timeline must start at the first real
            // sample — counting this block would insert a device-sized
            // A/V offset (5-21 ms) against the <8 ms gate.
            self.consumer.clear();
            out.fill(0.0);
            self.gain.set_target(0.0);
            return;
        } else {
            let got = self.consumer.pop_slice(out);
            if got < out.len() {
                // Underrun: silence tail + fade target to zero so the
                // recovery is a ramp, not a click.
                out[got..].fill(0.0);
                self.underruns.fetch_add(1, Ordering::Relaxed);
                self.gain.set_target(0.0);
            } else {
                let target = f32::from_bits(self.gain_bits.load(Ordering::Relaxed));
                self.gain.set_target(target);
            }
            for sample in out.iter_mut() {
                *sample *= self.gain.next();
            }
        }
        self.clock
            .advance((out.len() / usize::from(ENGINE_CHANNELS)) as u64);
    }
}

/// Dedicated `cpal` output engine: 48 kHz stereo f32 preferred (any
/// stereo f32 device rate accepted, samples resampled on push), SPSC
/// ring buffer between the editor thread and the audio callback, and
/// the [`MasterClock`] as A/V authority.
///
/// Threading: the callback owns the [`AudioEngineCore`] and only pops
/// samples, multiplies gain and advances atomics. The producer end sits
/// behind a mutex used **only** by control-thread calls
/// ([`push_samples`](Self::push_samples)); the callback never touches it.
pub struct CpalAudioEngine {
    stream: Option<cpal::Stream>,
    producer: Mutex<ringbuf::HeapProd<f32>>,
    clock: Arc<MasterClock>,
    sample_rate: u32,
    channels: u16,
    gain_bits: Arc<AtomicU32>,
    flush_requested: Arc<AtomicBool>,
    underruns: Arc<AtomicU64>,
    live: Arc<AtomicBool>,
}

impl CpalAudioEngine {
    /// Open the default output device and build (but do not start) the
    /// stream. `capacity_samples` bounds the SPSC ring in interleaved
    /// samples and must be > 0. Every failure is a typed
    /// [`EngineError::BackendFailure`] naming the cpal reason — never a
    /// panic, never silent.
    pub fn new(capacity_samples: usize) -> EngineResult<Self> {
        if capacity_samples == 0 {
            return Err(EngineError::InvalidArgument(
                "audio ring capacity must be > 0 samples",
            ));
        }
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| EngineError::BackendFailure("no default output device".to_string()))?;
        let backend = |reason: String| EngineError::BackendFailure(reason);
        let mut fallback: Option<cpal::SupportedStreamConfig> = None;
        let mut with_48k: Option<cpal::SupportedStreamConfig> = None;
        for range in device
            .supported_output_configs()
            .map_err(|e| backend(format!("cannot enumerate output configs: {e}")))?
        {
            if range.channels() != ENGINE_CHANNELS
                || range.sample_format() != cpal::SampleFormat::F32
            {
                continue;
            }
            if fallback.is_none() {
                fallback = Some(range.clone().with_max_sample_rate());
            }
            if let Some(cfg) = range.try_with_sample_rate(cpal::SampleRate(48_000)) {
                with_48k = Some(cfg);
                break;
            }
        }
        let supported = match with_48k.or(fallback) {
            Some(cfg) => cfg,
            None => match device.default_output_config() {
                Ok(cfg)
                    if cfg.channels() == ENGINE_CHANNELS
                        && cfg.sample_format() == cpal::SampleFormat::F32 =>
                {
                    cfg
                }
                _ => {
                    return Err(backend(
                        "no stereo f32 output configuration on the default device".to_string(),
                    ));
                }
            },
        };
        let sample_rate = supported.sample_rate().0;
        let channels = supported.channels();
        let clock = Arc::new(MasterClock::new(sample_rate)?);
        let (producer, consumer) = ringbuf::HeapRb::<f32>::new(capacity_samples).split();
        let underruns = Arc::new(AtomicU64::new(0));
        let flush_requested = Arc::new(AtomicBool::new(false));
        let mut core = AudioEngineCore::with_shared(
            consumer,
            Arc::clone(&clock),
            1.0,
            Arc::clone(&underruns),
            Arc::clone(&flush_requested),
        );
        let gain_bits = core.gain_handle();
        let live = Arc::new(AtomicBool::new(true));
        let err_live = Arc::clone(&live);
        let stream = device
            .build_output_stream(
                &supported.config(),
                move |data: &mut [f32], _info: &cpal::OutputCallbackInfo| {
                    core.render(data);
                },
                move |_err: cpal::StreamError| {
                    // Flag only: the callback path never allocates, locks
                    // or logs. `is_live()` surfaces the failure.
                    err_live.store(false, Ordering::Relaxed);
                },
                None,
            )
            .map_err(|e| backend(format!("cannot build output stream: {e}")))?;
        Ok(Self {
            stream: Some(stream),
            producer: Mutex::new(producer),
            clock,
            sample_rate,
            channels,
            gain_bits,
            flush_requested,
            underruns,
            live,
        })
    }

    /// Push 48 kHz stereo interleaved samples (the pipeline's normalized
    /// format). When the device rate differs, samples are resampled into
    /// the ring first (allocation here is fine — control thread only).
    /// Returns `true` when **every input sample** was queued; `false`
    /// means the ring could not take the whole chunk (partial writes
    /// are still queued — the caller must surface and restart the
    /// chunk). The verdict is in input-sample terms so callers never
    /// compare against device-rate counts.
    pub fn push_samples(&self, samples: &[f32]) -> bool {
        // Poison recovery: the mutex guards only this producer handle;
        // a panicked push cannot corrupt ring state, so the inner
        // producer stays valid and is reused explicitly.
        let mut producer = self
            .producer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.sample_rate == 48_000 {
            producer.push_slice(samples) == samples.len()
        } else {
            let converted =
                resample_interleaved(samples, 48_000, self.sample_rate, ENGINE_CHANNELS);
            let expected = converted.len();
            producer.push_slice(&converted) == expected
        }
    }

    /// Set the user gain target (sanitized, clamped `0.0..=1.0`). Applied
    /// slew-limited per sample in the callback — click-free.
    pub fn set_gain_target(&self, gain: f32) {
        self.gain_bits
            .store(sanitize_gain(gain).to_bits(), Ordering::Relaxed);
    }

    pub fn play(&self) -> EngineResult<()> {
        match &self.stream {
            Some(stream) => stream.play().map_err(|e| {
                EngineError::BackendFailure(format!("cannot start output stream: {e}"))
            }),
            None => Err(EngineError::BackendFailure(
                "output stream was already taken".to_string(),
            )),
        }
    }

    pub fn pause(&self) -> EngineResult<()> {
        match &self.stream {
            Some(stream) => stream.pause().map_err(|e| {
                EngineError::BackendFailure(format!("cannot pause output stream: {e}"))
            }),
            None => Err(EngineError::BackendFailure(
                "output stream was already taken".to_string(),
            )),
        }
    }

    /// Pause, drain stale ring contents through the callback, and
    /// reset the master clock. The ring consumer lives in the
    /// callback, so draining requires one resumed block: set the
    /// flush flag, start the stream briefly (the callback discards
    /// the ring, renders silence and does **not** advance the clock),
    /// wait bounded for the flag to be consumed, then pause quiescent
    /// while the clock resets. A device that never calls back fails
    /// typed instead of hanging. After `stop`, no stale sample can
    /// render and the next [`push_samples`](Self::push_samples) lands
    /// at clock position zero.
    pub fn stop(&self) -> EngineResult<()> {
        self.pause()?;
        self.flush_requested.store(true, Ordering::Relaxed);
        self.play()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
        while self.flush_requested.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        let consumed = !self.flush_requested.load(Ordering::Relaxed);
        let paused = self.pause();
        self.clock.reset();
        if !consumed {
            return Err(EngineError::BackendFailure(
                "audio flush was not consumed by the device callback".to_string(),
            ));
        }
        paused
    }

    #[must_use]
    pub fn clock(&self) -> Arc<MasterClock> {
        Arc::clone(&self.clock)
    }

    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    #[must_use]
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Number of underrun blocks observed by the callback so far.
    #[must_use]
    pub fn underrun_count(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    /// `false` once the cpal error callback has fired (device lost).
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.live.load(Ordering::Relaxed)
    }
}

impl Drop for CpalAudioEngine {
    fn drop(&mut self) {
        // Dropping the stream stops the callback; CPAL tears the device
        // stream down with it. `Option::take` leaves a valid empty state.
        self.stream.take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_engine_api::AudioBuffer;

    #[test]
    fn clock_position_is_derived_from_samples() {
        let clock = MasterClock::new(48_000).unwrap();
        assert_eq!(clock.position_ticks(), MediaTime::ZERO);
        assert_eq!(clock.advance(48_000), 48_000);
        assert_eq!(clock.position_ticks().as_ticks(), TICKS_PER_SECOND);
        assert_eq!(clock.advance(24_000), 72_000);
        assert_eq!(clock.position_ticks().as_ticks(), 180_000);
        clock.reset();
        assert_eq!(clock.played_samples(), 0);
        assert_eq!(clock.position_ticks(), MediaTime::ZERO);
    }

    #[test]
    fn clock_rejects_zero_sample_rate() {
        assert!(matches!(
            MasterClock::new(0),
            Err(EngineError::InvalidArgument(_))
        ));
        assert_eq!(samples_to_ticks(1_000, 0), MediaTime::ZERO);
    }

    #[test]
    fn clock_agrees_with_audio_buffer_durations() {
        // One second of 48 kHz mono audio must land on the same tick under
        // both the buffer math (engine-api) and the master clock.
        let buf = AudioBuffer::new(48_000, 1, MediaTime::ZERO, vec![0.0; 48_000]).unwrap();
        let clock = MasterClock::new(48_000).unwrap();
        clock.advance(buf.frame_count() as u64);
        assert_eq!(clock.position_ticks(), buf.end());
    }

    #[test]
    fn gain_ramp_hits_endpoints_midpoint_and_clamps() {
        assert_eq!(linear_gain(0.0, 1.0, 0, 100), 0.0);
        assert_eq!(linear_gain(0.0, 1.0, 50, 100), 0.5);
        assert_eq!(linear_gain(0.0, 1.0, 100, 100), 1.0);
        assert_eq!(linear_gain(0.0, 1.0, 10_000, 100), 1.0);
        assert_eq!(linear_gain(0.25, 0.75, 0, 0), 0.75);
        // Non-finite gains fail safe to silence, never NaN downstream.
        assert_eq!(linear_gain(f32::NAN, 1.0, 50, 100), 0.0);
        assert_eq!(linear_gain(0.0, f32::INFINITY, 50, 100), 0.0);
    }

    #[test]
    fn ticks_round_to_nearest_and_clock_saturates() {
        assert_eq!(samples_to_ticks(1, 48_000).as_ticks(), 3); // 2.5 -> 3
        assert_eq!(samples_to_ticks(1024, 44_100).as_ticks(), 2_786);
        let clock = MasterClock::new(48_000).unwrap();
        assert_eq!(clock.advance(u64::MAX), u64::MAX);
        assert_eq!(clock.advance(1), u64::MAX, "must saturate, not wrap");
    }

    #[test]
    fn resampler_preserves_dc_and_channels_independently() {
        // Identity rate clones.
        let input = vec![0.1, -0.2, 0.3, -0.4];
        assert_eq!(resample_interleaved(&input, 48_000, 48_000, 2), input);
        // DC survives halving exactly.
        assert_eq!(
            resample_interleaved(&[0.5; 8], 48_000, 24_000, 1),
            vec![0.5; 4]
        );
        // Stereo: L constant, R ramps; halving picks frames 0 and 2.
        let stereo = vec![1.0, 0.0, 1.0, 0.5, 1.0, 1.0, 1.0, 1.5];
        assert_eq!(
            resample_interleaved(&stereo, 48_000, 24_000, 2),
            vec![1.0, 0.0, 1.0, 1.0]
        );
        // Doubling interpolates the midpoint and clamps at the tail.
        assert_eq!(
            resample_interleaved(&[0.0, 1.0], 24_000, 48_000, 1),
            vec![0.0, 0.5, 1.0, 1.0]
        );
        // Invalid parameters yield empty output, never a panic.
        assert!(resample_interleaved(&input, 0, 48_000, 2).is_empty());
        assert!(resample_interleaved(&input, 48_000, 0, 2).is_empty());
        assert!(resample_interleaved(&input, 48_000, 24_000, 0).is_empty());
        assert!(resample_interleaved(&[], 48_000, 24_000, 2).is_empty());
    }

    #[test]
    fn smoothed_gain_slews_without_overshoot() {
        let mut gain = SmoothedGain::new(0.0, 1.0, 0.25);
        assert_eq!(gain.next(), 0.25);
        assert_eq!(gain.next(), 0.5);
        assert_eq!(gain.next(), 0.75);
        assert_eq!(gain.next(), 1.0);
        assert_eq!(gain.next(), 1.0);
        // NaN target fails safe toward silence in bounded steps.
        gain.set_target(f32::NAN);
        assert_eq!(gain.next(), 0.75);
        // Zero max_step falls back to the click-free default.
        let mut fallback = SmoothedGain::new(0.0, 1.0, 0.0);
        assert_eq!(fallback.next(), DEFAULT_GAIN_STEP);
        // Out-of-range targets clamp.
        let mut clamped = SmoothedGain::new(0.0, 5.0, 1.0);
        assert_eq!(clamped.next(), 1.0);
    }

    fn test_core(capacity: usize) -> (ringbuf::HeapProd<f32>, AudioEngineCore, Arc<MasterClock>) {
        let clock = Arc::new(MasterClock::new(48_000).unwrap());
        let (producer, consumer) = ringbuf::HeapRb::<f32>::new(capacity).split();
        let core = AudioEngineCore::new(consumer, Arc::clone(&clock), 1.0);
        (producer, core, clock)
    }

    #[test]
    fn core_render_is_exact_passthrough_at_unit_gain() {
        let (mut producer, mut core, clock) = test_core(64);
        assert_eq!(producer.push_slice(&[0.1, 0.2, 0.3, 0.4]), 4);
        let mut out = [0.0f32; 4];
        core.render(&mut out);
        assert_eq!(out, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(clock.played_samples(), 2, "two stereo frames rendered");
        assert_eq!(core.underrun_count(), 0);
    }

    #[test]
    fn core_underrun_fades_out_and_recovers_click_free() {
        let (mut producer, mut core, _clock) = test_core(8192);
        let ones = vec![1.0f32; 2048];
        assert_eq!(producer.push_slice(&ones), 2048);
        let mut block = vec![0.0f32; 2048];
        core.render(&mut block);
        assert!(block.iter().all(|s| *s == 1.0));

        // Underrun block: silence out, gain slewed to (near) zero.
        core.render(&mut block);
        assert!(block.iter().all(|s| *s == 0.0));
        assert_eq!(core.underrun_count(), 1);
        assert!(core.gain_current() < 0.01, "gain must slew toward silence");

        // Recovery: constant input re-enters through a bounded ramp —
        // every per-sample step is at most the slew step (no click).
        assert_eq!(producer.push_slice(&ones), 2048);
        core.render(&mut block);
        assert!(block[0] <= DEFAULT_GAIN_STEP + f32::EPSILON);
        for pair in block.windows(2) {
            assert!(
                (pair[1] - pair[0]).abs() <= DEFAULT_GAIN_STEP + f32::EPSILON,
                "recovery step {} -> {} exceeds the slew bound",
                pair[0],
                pair[1]
            );
        }
        assert_eq!(*block.last().unwrap(), 1.0);
    }

    #[test]
    fn core_flush_discards_stale_samples() {
        let (mut producer, mut core, clock) = test_core(64);
        assert_eq!(producer.push_slice(&[0.9, 0.9, 0.9, 0.9]), 4);
        core.flush_requested.store(true, Ordering::Relaxed);
        let mut out = [0.0f32; 4];
        core.render(&mut out);
        assert!(out.iter().all(|s| *s == 0.0), "flush block must be silent");
        // The flush block must not burn timeline: chunk restarts add
        // zero A/V offset.
        assert_eq!(
            clock.played_samples(),
            0,
            "flush must not advance the clock"
        );

        // Stale 0.9 samples were discarded; only the new push renders.
        assert_eq!(producer.push_slice(&[0.5, 0.5, 0.5, 0.5]), 4);
        core.render(&mut out);
        assert!(out.iter().all(|s| *s > 0.4 && *s < 0.6), "got {out:?}");
        assert_eq!(clock.played_samples(), 2, "one stereo block of 4 samples");
    }

    #[test]
    fn master_clock_drift_is_zero_over_simulated_sixty_minutes() {
        // 60 min at 48 kHz rendered through the real callback core in
        // 1024-frame blocks: position must equal exactly 3600 s of
        // ticks. The Phase 1 gate allows < 8 ms (= 960 ticks at
        // 120_000 ticks/s); absolute-sample derivation gives 0.
        let (mut producer, mut core, clock) = test_core(4096);
        let chunk = vec![0.25f32; 2048];
        let mut block = vec![0.0f32; 2048];
        let blocks: u64 = 168_750; // 168_750 * 1024 frames = 172_800_000 = 3600 s
        for _ in 0..blocks {
            assert_eq!(producer.push_slice(&chunk), 2048);
            core.render(&mut block);
        }
        assert_eq!(core.underrun_count(), 0);
        assert_eq!(clock.played_samples(), 172_800_000);
        let expected_ticks = 3600 * TICKS_PER_SECOND;
        assert_eq!(clock.position_ticks().as_ticks(), expected_ticks);
        let drift_ticks = (clock.position_ticks().as_ticks() - expected_ticks).abs();
        assert!(
            drift_ticks < 960,
            "drift {drift_ticks} ticks must stay < 8 ms"
        );
    }

    #[test]
    fn cpal_engine_constructs_or_fails_typed_never_panics() {
        // Headless CI may have no output device: a typed BackendFailure
        // is correct there. With a device, construction + push + stop
        // must work without ever starting audible output in tests.
        match CpalAudioEngine::new(8192) {
            Ok(engine) => {
                assert!(engine.sample_rate() > 0);
                assert_eq!(engine.channels(), ENGINE_CHANNELS);
                assert!(engine.is_live());
                assert!(
                    engine.push_samples(&vec![0.0; 480]),
                    "silence must fit the empty ring"
                );
                engine.set_gain_target(0.5);
                assert!(matches!(
                    engine.stop(),
                    Ok(()) | Err(EngineError::BackendFailure(_))
                ));
            }
            Err(EngineError::BackendFailure(_)) => {}
            Err(other) => panic!("unexpected error variant: {other}"),
        }
        assert!(matches!(
            CpalAudioEngine::new(0),
            Err(EngineError::InvalidArgument(_))
        ));
    }
}
