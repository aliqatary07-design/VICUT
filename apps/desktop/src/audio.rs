//! Live audio output for the desktop app, via rodio/cpal.
//!
//! `vicut-media` decodes and mixes PCM (ffmpeg child process, pure Rust);
//! this module only owns the output device. rodio is used with
//! `default-features = false`: in rodio 0.20 the cpal backend is
//! unconditional and the optional features are the symphonia decoders,
//! which we deliberately do not ship — every sample played here was
//! already decoded by `vicut-media`.
//!
//! Verified rodio 0.20.1 API (registry source):
//! - `OutputStream::try_default() -> Result<(OutputStream, OutputStreamHandle), StreamError>`
//!   (keeps trying other devices when the default one fails).
//! - `Sink::try_new(&OutputStreamHandle) -> Result<Sink, PlayError>`.
//! - `Sink::append(source)` for `S: Source + Send + 'static`.
//! - `rodio::buffer::SamplesBuffer::<f32>::new(channels, sample_rate, data)`
//!   (panics on zero channels/rate — guarded below).
//! - The `OutputStream` must stay alive or playback ends, so the engine
//!   owns it for the whole session.
//!
//! Initialization is graceful: with no output device (headless CI,
//! missing ALSA, …) the engine logs once and every call becomes a no-op.

use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, OutputStreamHandle, Sink};

/// Owner of the cpal output stream and the current playback sink.
pub struct DesktopAudioEngine {
    /// Kept alive for the session; dropping it ends playback.
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    sink: Option<Sink>,
}

impl DesktopAudioEngine {
    /// Open the default output device. On failure the engine is a no-op
    /// (logged once) rather than an error — the app must run headless.
    pub fn new() -> Self {
        match OutputStream::try_default() {
            Ok((stream, handle)) => DesktopAudioEngine {
                _stream: Some(stream),
                handle: Some(handle),
                sink: None,
            },
            Err(err) => {
                eprintln!("vicut-desktop: no audio output device ({err}); playback disabled");
                DesktopAudioEngine {
                    _stream: None,
                    handle: None,
                    sink: None,
                }
            }
        }
    }

    pub fn is_available(&self) -> bool {
        self.handle.is_some()
    }

    /// Replace any current playback with `samples` (interleaved, `channels`
    /// wide, at `sample_rate` Hz). Returns `true` only when the samples
    /// were actually queued; `false` when unavailable or given
    /// empty/zero-configuration samples (rodio would panic on those), so
    /// callers can surface the failure instead of staying silent.
    pub fn play_samples(&mut self, samples: Vec<f32>, sample_rate: u32, channels: u16) -> bool {
        if samples.is_empty() || sample_rate == 0 || channels == 0 {
            return false;
        }
        let Some(handle) = self.handle.clone() else {
            return false;
        };
        self.stop();
        match Sink::try_new(&handle) {
            Ok(sink) => {
                sink.append(SamplesBuffer::<f32>::new(channels, sample_rate, samples));
                self.sink = Some(sink);
                true
            }
            Err(err) => {
                eprintln!("vicut-desktop: audio sink unavailable ({err}); playback skipped");
                false
            }
        }
    }

    /// Queue more samples behind the current sink position (seamless
    /// chunk prefetch during playback). Returns `false` when there is no
    /// live sink to append to, so the caller can restart the chunk
    /// instead of staying silent.
    pub fn append_samples(&mut self, samples: Vec<f32>, sample_rate: u32, channels: u16) -> bool {
        if samples.is_empty() || sample_rate == 0 || channels == 0 {
            return false;
        }
        match &self.sink {
            Some(sink) => {
                sink.append(SamplesBuffer::<f32>::new(channels, sample_rate, samples));
                true
            }
            None => false,
        }
    }

    /// Whether a sink exists (playing or paused).
    pub fn has_sink(&self) -> bool {
        self.sink.is_some()
    }

    /// Pause the current sink in place (chunk position preserved for an
    /// instant resume). No-op without a sink.
    pub fn pause(&mut self) {
        if let Some(sink) = &self.sink {
            sink.pause();
        }
    }

    /// Resume a paused sink. Returns `true` when a sink exists and was
    /// resumed (also `true`, as a no-op, when already playing — callers
    /// use it as "audio is flowing from the buffered chunk").
    pub fn resume(&mut self) -> bool {
        match &self.sink {
            Some(sink) => {
                sink.play();
                true
            }
            None => false,
        }
    }

    /// Halt playback immediately (dropping the sink silences the stream).
    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
    }
}

impl Default for DesktopAudioEngine {
    fn default() -> Self {
        Self::new()
    }
}
