//! Live audio output for the desktop app, via `vicut-audio` (cpal +
//! lock-free ring buffer + `MasterClock`).
//!
//! `vicut-media` decodes and mixes PCM (native symphonia, FFmpeg
//! fallback); this module owns the output device. Playback-position
//! authority is the engine's master clock: the editor reads
//! [`DesktopAudioEngine::position_ticks`] while audio flows and locks
//! the playhead — and therefore video — to it (A/V drift < 8 ms gate).
//!
//! Initialization is graceful: with no output device (headless CI,
//! missing audio stack, …) the engine logs once and every call reports
//! failure (`false`) so the editor status line can surface it — the
//! app must still run headless.

use vicut_audio::CpalAudioEngine;
use vicut_core::MediaTime;

/// Ring capacity in interleaved samples (~16 s of 48 kHz stereo) —
/// comfortably above the editor's 10 s audio chunk plus prefetch.
const RING_CAPACITY_SAMPLES: usize = 1_572_864;

/// Owner of the cpal output stream (inside `vicut-audio`) and the
/// timeline anchor of the currently queued chunk.
pub struct DesktopAudioEngine {
    engine: Option<CpalAudioEngine>,
    /// Timeline tick of the first queued sample; valid while `flowing`.
    base_tick: i64,
    /// True while device time advances from `base_tick` (set on
    /// successful play/resume, cleared on pause/stop) — gates
    /// [`DesktopAudioEngine::position_ticks`].
    flowing: bool,
}

impl DesktopAudioEngine {
    /// Open the default output device. On failure the engine is inert
    /// (logged once) rather than an error — the app must run headless.
    pub fn new() -> Self {
        match CpalAudioEngine::new(RING_CAPACITY_SAMPLES) {
            Ok(engine) => DesktopAudioEngine {
                engine: Some(engine),
                base_tick: 0,
                flowing: false,
            },
            Err(err) => {
                eprintln!("vicut-desktop: no audio output device ({err}); playback disabled");
                DesktopAudioEngine {
                    engine: None,
                    base_tick: 0,
                    flowing: false,
                }
            }
        }
    }

    /// Replace any current playback with `samples` (interleaved
    /// stereo at 48 kHz) whose first frame sits at `base_tick`.
    /// Returns `true` only when every sample was queued and the device
    /// started; `false` when unavailable or given empty/wrong-format
    /// samples, so callers surface the failure instead of staying
    /// silent.
    pub fn play_samples_at(
        &mut self,
        samples: Vec<f32>,
        sample_rate: u32,
        channels: u16,
        base_tick: i64,
    ) -> bool {
        if samples.is_empty() || sample_rate != 48_000 || channels != 2 {
            eprintln!(
                "vicut-desktop: refusing non-48kHz-stereo chunk \
                 (rate={sample_rate}, channels={channels}, samples={})",
                samples.len()
            );
            return false;
        }
        let Some(engine) = self.engine.as_ref() else {
            return false;
        };
        // Flush stale audio and reset the master clock so position
        // reads from the new chunk's first frame. `flowing` clears
        // FIRST: if stop fails we must not keep reporting a stale
        // clock position as live (the editor would lock to it).
        self.flowing = false;
        if let Err(err) = engine.stop() {
            eprintln!("vicut-desktop: audio stop before replay failed ({err})");
            return false;
        }
        if !engine.push_samples(&samples) {
            eprintln!("vicut-desktop: audio ring buffer full; chunk not queued");
            return false;
        }
        match engine.play() {
            Ok(()) => {
                self.base_tick = base_tick;
                self.flowing = true;
                true
            }
            Err(err) => {
                eprintln!("vicut-desktop: audio play failed ({err})");
                false
            }
        }
    }

    /// Queue more samples behind the current position (seamless chunk
    /// prefetch during playback). Returns `false` when there is no
    /// live engine or the ring cannot take the whole chunk, so the
    /// caller can restart the chunk instead of staying silent.
    pub fn append_samples(&mut self, samples: Vec<f32>, sample_rate: u32, channels: u16) -> bool {
        if samples.is_empty() || sample_rate != 48_000 || channels != 2 {
            return false;
        }
        let Some(engine) = self.engine.as_ref() else {
            return false;
        };
        engine.push_samples(&samples)
    }

    /// Current timeline position from the master clock, when audio is
    /// flowing from a known base. `None` while paused/stopped — the
    /// editor then advances by wall clock.
    pub fn position_ticks(&self) -> Option<MediaTime> {
        if !self.flowing {
            return None;
        }
        let engine = self.engine.as_ref()?;
        Some(MediaTime(
            self.base_tick + engine.clock().position_ticks().as_ticks(),
        ))
    }

    /// Pause the device in place (ring + clock preserved for an
    /// instant resume). No-op without an engine.
    pub fn pause(&mut self) {
        self.flowing = false;
        if let Some(engine) = &self.engine {
            if let Err(err) = engine.pause() {
                eprintln!("vicut-desktop: audio pause failed ({err})");
            }
        }
    }

    /// Resume a paused device. Returns `true` when the device is
    /// playing again (also `true`, as a no-op, when already playing —
    /// callers use it as "audio is flowing from the buffered chunk").
    pub fn resume(&mut self) -> bool {
        let Some(engine) = self.engine.as_ref() else {
            return false;
        };
        match engine.play() {
            Ok(()) => {
                self.flowing = true;
                true
            }
            Err(err) => {
                eprintln!("vicut-desktop: audio resume failed ({err})");
                false
            }
        }
    }

    /// Halt playback immediately and flush queued audio.
    pub fn stop(&mut self) {
        self.flowing = false;
        if let Some(engine) = &self.engine {
            if let Err(err) = engine.stop() {
                eprintln!("vicut-desktop: audio stop failed ({err})");
            }
        }
    }
}

impl Default for DesktopAudioEngine {
    fn default() -> Self {
        Self::new()
    }
}
