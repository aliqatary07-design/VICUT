use super::preview_ops::stream_frame_index;
use super::*;

/// How a decoded audio window is queued into the engine.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AudioQueueMode {
    /// Replace the sink with a fresh chunk at the playhead.
    Replace,
    /// Append behind the currently playing chunk (prefetch).
    Append,
}

/// What the transport ticker must do about audio on this tick. Pure
/// logic so the no-restart-storm guarantee is unit-testable without GPUI:
/// normal forward ticks inside the buffered chunk do NOTHING.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AudioAction {
    /// Buffered chunk covers the playhead (or a decode is in flight).
    None,
    /// Playhead left the buffered chunk: decode a fresh chunk there.
    StartChunk,
    /// Playhead nears the chunk end: prefetch + append the next chunk.
    PrefetchNext,
}

pub(super) fn audio_action(
    playhead: i64,
    chunk_start: i64,
    chunk_end: i64,
    start_pending: bool,
    prefetch_pending: bool,
) -> AudioAction {
    if start_pending {
        return AudioAction::None;
    }
    if playhead < chunk_start || playhead >= chunk_end {
        return AudioAction::StartChunk;
    }
    if !prefetch_pending && playhead >= chunk_end - AUDIO_PREFETCH_TICKS {
        return AudioAction::PrefetchNext;
    }
    AudioAction::None
}

/// Source-tick span `[start, end)` of `path` that timeline window
/// `[window_start, window_end)` actually reads across its segments
/// (speed-scaled), so range decodes fetch only what playback needs.
pub(super) fn needed_source_range(
    segments: &[AudioMixSegment],
    path: &Path,
    window_start: i64,
    window_end: i64,
) -> (i64, i64) {
    let mut start = i64::MAX;
    let mut end = i64::MIN;
    for seg in segments.iter().filter(|s| s.path == path) {
        let seg_end = seg.timeline_start_ticks + seg.duration_ticks;
        let ov_start = window_start.max(seg.timeline_start_ticks);
        let ov_end = window_end.min(seg_end);
        if ov_start >= ov_end {
            continue;
        }
        let at = |t: i64| -> i64 {
            (seg.source_in_ticks as f64 + (t - seg.timeline_start_ticks) as f64 * seg.speed).floor()
                as i64
        };
        start = start.min(at(ov_start));
        end = end.max(at(ov_end));
    }
    if start == i64::MAX {
        let clamped = window_start.max(0);
        return (clamped, clamped);
    }
    (start.max(0), end.max(0))
}

impl EditorState {
    // -- transport -------------------------------------------------------------

    #[must_use]
    pub fn duration_ticks(&self) -> i64 {
        project_duration_ticks(&self.project)
    }

    pub fn seek(&mut self, ticks: i64) {
        let duration = self.duration_ticks();
        self.timeline.seek(ticks, duration);
        // Explicit seeks always re-buffer audio from the new position.
        self.audio_chunk_start = i64::MIN;
        self.audio_chunk_end = i64::MIN;
        // …and invalidate the sequential video stream (reopens at the
        // new playhead on the next playback tick).
        self.video_stream = None;
        self.video_stream_key = None;
    }

    /// Jump ±1 second (transport shortcut; clamped to the timeline).
    pub fn seek_by_seconds(&mut self, seconds: i64) {
        self.seek(self.timeline.playhead_ticks + seconds * 120_000);
    }

    pub fn step_frames(&mut self, frames: i64) {
        let duration = self.duration_ticks();
        self.timeline
            .step_frames(frames, self.project.fps, duration);
        self.audio_chunk_start = i64::MIN;
        self.audio_chunk_end = i64::MIN;
        self.video_stream = None;
        self.video_stream_key = None;
    }

    pub fn seek_to_start(&mut self) {
        self.seek(0);
    }

    pub fn seek_to_end(&mut self) {
        self.seek(self.duration_ticks());
    }

    pub fn toggle_play(&mut self) {
        if self.duration_ticks() <= 0 {
            self.status = "Nothing to play — the timeline is empty.".to_string();
            return;
        }
        self.playing = !self.playing;
        self.last_playback_at = self.playing.then(Instant::now);
        if !self.playing {
            // Pause in place: the buffered chunk and sink survive, so
            // resuming is instant and sample-accurate.
            self.pause_audio_playback();
        }
        if self.playing && self.timeline.playhead_ticks >= self.duration_ticks() {
            self.seek(0);
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.last_playback_at = None;
        self.stop_audio_playback();
    }

    /// Advance the playhead by `delta_ticks` (driven by the UI ticker while
    /// playing). Stops at the end, like the web transport.
    pub fn advance(&mut self, delta_ticks: i64) {
        if !self.playing {
            return;
        }
        let duration = self.duration_ticks();
        let next = self.timeline.playhead_ticks + delta_ticks;
        if next >= duration {
            if self.loop_playback {
                self.timeline.seek(0, duration);
                self.stop_audio_playback();
            } else {
                self.timeline.seek(duration, duration);
                self.playing = false;
                self.last_playback_at = None;
                self.stop_audio_playback();
            }
        } else {
            self.timeline.seek(next, duration);
        }
    }

    pub fn go_to_prev_edit(&mut self) {
        let at = self.timeline.playhead_ticks;
        if let Some(point) = crate::timeline_state::prev_edit_point(&self.project, at) {
            self.seek(point);
        }
    }

    pub fn go_to_next_edit(&mut self) {
        let at = self.timeline.playhead_ticks;
        if let Some(point) = crate::timeline_state::next_edit_point(&self.project, at) {
            self.seek(point);
        }
    }

    // -- live audio playback ---------------------------------------------------

    /// Collect the audible clips as mix segments: solo-respecting, muted
    /// tracks excluded, video lanes only when visible, missing/unresolved
    /// assets skipped. Compound children are expanded (parent fades are
    /// forbidden by core validation, so children carry no fades); multicam
    /// uses the angle active at the clip start.
    pub fn collect_audio_segments(&self) -> Vec<AudioMixSegment> {
        let any_solo = std::iter::once(&self.project.tracks.main)
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .any(|t| t.solo);
        let audible = |track: &vicut_core::Track| track.solo || (!track.muted && !any_solo);
        let mut segments = Vec::new();
        for track in
            std::iter::once(&self.project.tracks.main).chain(self.project.tracks.overlay.iter())
        {
            if track.visible && audible(track) {
                for clip in &track.clips {
                    segments.extend(self.clip_audio_segments(clip));
                }
            }
        }
        for track in &self.project.tracks.audio {
            if audible(track) {
                for clip in &track.clips {
                    segments.extend(self.clip_audio_segments(clip));
                }
            }
        }
        segments
    }

    fn clip_audio_segments(&self, clip: &vicut_core::Clip) -> Vec<AudioMixSegment> {
        let asset_path = |asset_id: &str| -> Option<PathBuf> {
            self.assets
                .iter()
                .find(|a| {
                    a.id == asset_id && !a.missing && a.has_audio && a.kind != MediaKind::Image
                })
                .map(|a| a.path.clone())
        };
        if let Some(compound) = &clip.compound {
            return vicut_core::expand_compound(clip.start, clip.duration, &compound.clips)
                .iter()
                .filter_map(|child| {
                    let path = asset_path(child.asset_id.as_ref()?)?;
                    Some(AudioMixSegment {
                        path,
                        timeline_start_ticks: child.start.as_ticks(),
                        duration_ticks: child.duration.as_ticks(),
                        source_in_ticks: child.source_in.as_ticks(),
                        speed: child.speed as f64,
                        volume: child.volume,
                        fade_in_ticks: 0,
                        fade_out_ticks: 0,
                    })
                })
                .collect();
        }
        let (asset_id, source_in) = match clip
            .multicam
            .as_ref()
            .and_then(vicut_core::resolve_multicam_source)
        {
            Some(angle) => match &angle.asset_id {
                Some(id) => (id.clone(), angle.source_in),
                None => return Vec::new(),
            },
            None => match &clip.asset_id {
                Some(id) => (id.clone(), clip.source_in),
                None => return Vec::new(),
            },
        };
        let Some(path) = asset_path(&asset_id) else {
            return Vec::new();
        };
        vec![AudioMixSegment {
            path,
            timeline_start_ticks: clip.start.as_ticks(),
            duration_ticks: clip.duration.as_ticks(),
            source_in_ticks: source_in.as_ticks(),
            speed: clip.speed as f64,
            volume: clip.volume,
            fade_in_ticks: clip.fade_in.as_ticks(),
            fade_out_ticks: clip.fade_out.as_ticks(),
        }]
    }

    /// Start a fresh audio chunk at the playhead (10s window, range
    /// decodes). Decoding/mixing runs on the background executor; the
    /// generation token discards stale results. Called only on play,
    /// explicit seeks (chunk invalidated), edits, and loop wraps —
    /// never per forward tick (see `after_playhead_move`).
    pub fn start_audio_playback(&mut self, cx: &mut Context<Self>) {
        if !self.playing || self.audio_start_pending {
            return;
        }
        let window_start = self.timeline.playhead_ticks;
        let window_end = (window_start + AUDIO_CHUNK_TICKS)
            .min(self.duration_ticks())
            .max(window_start);
        if window_end <= window_start {
            return;
        }
        self.audio_start_pending = true;
        self.queue_audio_window(cx, window_start, window_end, AudioQueueMode::Replace);
    }

    /// Decode+mix one timeline window on the background executor and queue
    /// it into the engine per `mode`. Per-asset range decodes (only the
    /// source span this window reads) keep RAM and startup latency
    /// proportional to the window, not the whole file.
    fn queue_audio_window(
        &mut self,
        cx: &mut Context<Self>,
        window_start: i64,
        window_end: i64,
        mode: AudioQueueMode,
    ) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        let play_gen = self.audio_gen;
        let captured_chunk_start = self.audio_chunk_start;
        let window_duration = window_end - window_start;
        let segments = self.collect_audio_segments();
        if segments.is_empty() {
            self.audio_start_pending = false;
            self.audio_prefetch_pending = false;
            if mode == AudioQueueMode::Append {
                // Nothing audible ahead either: extend silently so the
                // ticker does not re-decide every frame.
                self.audio_chunk_end = window_end;
            }
            return;
        }
        let cache = self.audio_cache.clone();
        // Native (symphonia) decoding needs no FFmpeg binaries; only the
        // explicit FFmpeg fallback does.
        let native_enabled = self.settings.native_decode_enabled();
        let bins = self.media_binaries().ok();
        if bins.is_none() && !native_enabled {
            self.status =
                "Audio unavailable: FFmpeg not found and native decode is disabled in Settings."
                    .to_string();
            self.audio_start_pending = false;
            self.audio_prefetch_pending = false;
            return;
        }
        let bg = cx.background_executor().spawn(async move {
            let mut decoded: std::collections::HashMap<PathBuf, DecodedAudio> =
                std::collections::HashMap::new();
            let mut errors: Vec<String> = Vec::new();
            for seg in &segments {
                if decoded.contains_key(&seg.path) {
                    continue;
                }
                // Only the source span this window actually reads.
                let (src_start, src_end) =
                    needed_source_range(&segments, &seg.path, window_start, window_end);
                let cached = cache
                    .lock()
                    .ok()
                    .and_then(|mut c| c.get(&seg.path, AUDIO_SAMPLE_RATE, src_start).cloned());
                let audio = match cached {
                    Some(audio) => audio,
                    None => match decode_audio_range_auto(
                        bins.as_ref(),
                        &seg.path,
                        AUDIO_SAMPLE_RATE,
                        src_start,
                        (src_end - src_start).max(0),
                        native_enabled,
                    ) {
                        Ok(audio) => {
                            if let Ok(mut c) = cache.lock() {
                                c.put(&seg.path, AUDIO_SAMPLE_RATE, src_start, audio.clone());
                            }
                            audio
                        }
                        Err(err) => {
                            // Skip the failed segment and mix what decodes;
                            // one silent/corrupt file must not mute playback.
                            errors.push(format!("{}: {err}", seg.path.display()));
                            continue;
                        }
                    },
                };
                decoded.insert(seg.path.clone(), audio);
            }
            let pairs: Vec<(&AudioMixSegment, &DecodedAudio)> = segments
                .iter()
                .filter_map(|s| decoded.get(&s.path).map(|a| (s, a)))
                .collect();
            if pairs.is_empty() {
                let reason = if errors.is_empty() {
                    "no audio could be decoded".to_string()
                } else {
                    errors.join("; ")
                };
                return Err(reason);
            }
            Ok::<Vec<f32>, String>(mix_audio_window(
                &pairs,
                window_start,
                window_duration,
                AUDIO_SAMPLE_RATE,
            ))
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = bg.await;
            weak.update(cx, |editor, _cx| {
                match mode {
                    AudioQueueMode::Replace => {
                        editor.audio_start_pending = false;
                        if editor.audio_gen != play_gen || !editor.playing {
                            return;
                        }
                        match result {
                            Ok(mut samples) if !samples.is_empty() => {
                                // The decode may have finished after the
                                // playhead moved inside the window: drop
                                // head samples already passed so audio
                                // stays aligned to the MasterClock base.
                                let playhead = editor.timeline.playhead_ticks;
                                let skip_ticks = (playhead - window_start).max(0);
                                let skip_samples = ((skip_ticks as usize)
                                    .saturating_mul(AUDIO_SAMPLE_RATE as usize)
                                    / 120_000)
                                    * 2;
                                if skip_samples >= samples.len() {
                                    editor.status = "Audio chunk already played (decode \
                                                     lagged behind the playhead)."
                                        .to_string();
                                    return;
                                }
                                if skip_samples > 0 {
                                    samples.drain(..skip_samples);
                                }
                                editor.master_eq.process_stereo(&mut samples);
                                editor.master_dynamics.process_stereo(&mut samples);
                                editor.lufs_meter.push_stereo(&samples);
                                editor.audio_lufs = Some(editor.lufs_meter.integrated_lufs());
                                if editor.audio_engine.play_samples_at(
                                    samples,
                                    AUDIO_SAMPLE_RATE,
                                    2,
                                    playhead,
                                ) {
                                    editor.audio_chunk_start = window_start;
                                    editor.audio_chunk_end = window_end;
                                } else {
                                    editor.status =
                                        "Audio playback failed to start (no output device)."
                                            .to_string();
                                }
                            }
                            Ok(_) => {
                                editor.status = "No audible audio at the playhead.".to_string();
                            }
                            Err(message) => {
                                editor.status = format!("Audio unavailable: {message}");
                            }
                        }
                    }
                    AudioQueueMode::Append => {
                        editor.audio_prefetch_pending = false;
                        if editor.audio_gen != play_gen
                            || !editor.playing
                            || editor.audio_chunk_start != captured_chunk_start
                        {
                            return;
                        }
                        match result {
                            Ok(mut samples) if !samples.is_empty() => {
                                editor.master_eq.process_stereo(&mut samples);
                                editor.master_dynamics.process_stereo(&mut samples);
                                editor.lufs_meter.push_stereo(&samples);
                                editor.audio_lufs = Some(editor.lufs_meter.integrated_lufs());
                                if editor
                                    .audio_engine
                                    .append_samples(samples, AUDIO_SAMPLE_RATE, 2)
                                {
                                    editor.audio_chunk_end = window_end;
                                } else {
                                    // Sink vanished: force a fresh chunk on
                                    // the next ticker decision.
                                    editor.audio_chunk_start = i64::MIN;
                                    editor.audio_chunk_end = i64::MIN;
                                }
                            }
                            Ok(_) => {
                                // Silent window ahead: extend the buffered
                                // range so we don't re-prefetch every tick.
                                editor.audio_chunk_end = window_end;
                            }
                            Err(message) => {
                                editor.status = format!("Audio unavailable: {message}");
                            }
                        }
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Ticker hook, called every frame while the transport runs. Acts
    /// only on chunk boundaries: resumes a paused sink, starts a fresh
    /// chunk when the playhead left the buffered window (play, explicit
    /// seek/edit — chunk invalidated in `seek` — loop wrap), or
    /// prefetches + appends the next chunk near the end. Normal forward
    /// ticks inside the buffered chunk do nothing: no decode storms, no
    /// generation bumps, no discarded in-flight decodes.
    pub fn after_playhead_move(&mut self, cx: &mut Context<Self>) {
        if !self.playing {
            return;
        }
        let playhead = self.timeline.playhead_ticks;
        if playhead >= self.audio_chunk_start && playhead < self.audio_chunk_end {
            // Inside the buffered chunk: keep audio flowing (also
            // un-pauses after a pause toggle; already-playing sinks
            // treat this as a no-op).
            self.audio_engine.resume();
        }
        match audio_action(
            playhead,
            self.audio_chunk_start,
            self.audio_chunk_end,
            self.audio_start_pending,
            self.audio_prefetch_pending,
        ) {
            AudioAction::None => {}
            AudioAction::StartChunk => self.start_audio_playback(cx),
            AudioAction::PrefetchNext => self.start_audio_prefetch(cx),
        }
    }

    /// Prefetch + append the chunk right after the buffered one.
    fn start_audio_prefetch(&mut self, cx: &mut Context<Self>) {
        if !self.playing || self.audio_prefetch_pending || self.audio_start_pending {
            return;
        }
        let window_start = self.audio_chunk_end;
        let window_end = (window_start + AUDIO_CHUNK_TICKS)
            .min(self.duration_ticks())
            .max(window_start);
        if window_end <= window_start {
            return;
        }
        self.audio_prefetch_pending = true;
        self.queue_audio_window(cx, window_start, window_end, AudioQueueMode::Append);
    }

    /// Pause in place (chunk + sink survive for an instant resume) and
    /// invalidate any in-flight decode.
    pub fn pause_audio_playback(&mut self) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        self.audio_start_pending = false;
        self.audio_prefetch_pending = false;
        self.audio_engine.pause();
    }

    /// Silence playback now and invalidate any in-flight mix.
    pub fn stop_audio_playback(&mut self) {
        self.audio_gen = self.audio_gen.wrapping_add(1);
        self.audio_chunk_start = i64::MIN;
        self.audio_chunk_end = i64::MIN;
        self.audio_start_pending = false;
        self.audio_prefetch_pending = false;
        // Loop wraps and edit-stops also invalidate the video stream;
        // dropping the last Arc kills its ffmpeg child via RAII.
        self.video_stream = None;
        self.video_stream_key = None;
        self.audio_engine.stop();
        self.lufs_meter = vicut_audio::dsp::LufsMeter::new(AUDIO_SAMPLE_RATE as f32);
        self.audio_lufs = None;
    }

    /// True when playback is running but no animation-frame pump arrived
    /// for a while (window occluded or frame callbacks throttled). The
    /// background ticker then advances by the real elapsed time so the
    /// playhead never freezes behind the audio clock.
    #[must_use]
    pub fn playback_stalled(&self) -> bool {
        self.playing
            && self
                .last_playback_at
                .map_or(true, |last| last.elapsed() >= Duration::from_millis(120))
    }

    /// Vsync-driven playback pump: advance the playhead by the real time
    /// elapsed since the previous animation frame, keep the audio chunks
    /// fed, and install the next preview frame. Called every frame while
    /// playing so frames land on vsync instead of a drifting fixed timer.
    pub fn playback_advance(&mut self, cx: &mut Context<Self>) {
        if !self.playing {
            self.last_playback_at = None;
            return;
        }
        let now = Instant::now();
        let delta = self
            .last_playback_at
            .replace(now)
            .map_or(Duration::ZERO, |previous| now.duration_since(previous));
        let dt_ticks = (delta.as_secs_f64() * 120_000.0).round() as i64;
        // A/V sync: while audio is flowing, the cpal MasterClock is the
        // authority and the playhead locks to it (sample-exact, so drift
        // stays far under the 8ms gate); wall-clock dt is only the
        // fallback when no audio clock is flowing.
        let step = match self.audio_engine.position_ticks() {
            Some(target)
                if target.as_ticks() >= self.timeline.playhead_ticks
                    && target.as_ticks() <= self.duration_ticks() =>
            {
                target.as_ticks() - self.timeline.playhead_ticks
            }
            _ => dt_ticks,
        };
        self.advance(step);
        if !self.playing {
            // Reached the end: repaint so the transport updates.
            cx.notify();
            return;
        }
        self.after_playhead_move(cx);
        self.pump_playback_frame(cx);
        cx.notify();
    }

    /// Install this tick's preview frame. With one plain video layer the
    /// persistent stream supplies it with an O(1) channel pop on the UI
    /// thread; everything else keeps the coalesced background decode.
    fn pump_playback_frame(&mut self, cx: &mut Context<Self>) {
        let tick = self.timeline.playhead_ticks;
        if let Some((installed, rev, _)) = &self.preview_image
            && *installed == tick
            && *rev == self.rev
        {
            return; // this playhead already has its frame (watchdog + vsync)
        }
        let frame = self.preview_frame();
        let Some((path, source_tick, opacity)) = self.stream_candidate(&frame) else {
            // Gap / multi-layer / retimed playback: no single 1:1 stream.
            self.video_stream = None;
            self.video_stream_key = None;
            let has_ready_layer = frame
                .layers
                .iter()
                .any(|l| l.status == LayerStatus::Ready && l.path.is_some());
            if !has_ready_layer {
                if let Some(old) = self.preview_image.take() {
                    self.prev_frames_to_drop.push(old.2);
                }
                self.preview_error = None;
            } else if self.preview_needs_frame() {
                self.request_preview_decode_with(&frame, cx);
            }
            return;
        };
        if !self.stream_is_current(&path, tick, source_tick) {
            // Open a stream here; the decode path also fills this tick
            // with one single-frame decode while ffmpeg starts.
            self.video_stream = None;
            self.video_stream_key = None;
            if !self.preview_decode_pending {
                self.request_preview_decode_with(&frame, cx);
            }
            return;
        }
        let (Some(state_arc), Some(key)) =
            (self.video_stream.clone(), self.video_stream_key.clone())
        else {
            return;
        };
        let target = stream_frame_index(key.tick, tick, self.project.fps.ticks_per_frame());
        let mut restart = false;
        let mut skipped_frames: u64 = 0;
        let mut stream_error: Option<String> = None;
        let popped = {
            let Ok(mut state) = state_arc.lock() else {
                return;
            };
            if state.next_index > target.saturating_add(1) {
                // Stream position is more than one frame past the playhead
                // (unjournaled backward jump): reopen cleanly.
                restart = true;
                None
            } else if state.next_index == target.saturating_add(1) {
                // Normal case: this tick's frame was already handed out on
                // an earlier pump and the playhead has not crossed into the
                // next frame yet. Hold it — restarting here used to kill
                // and respawn ffmpeg almost every frame, which is the
                // stutter users saw.
                stream_error = state.stream.take_stream_error();
                None
            } else {
                // Drop frames the playhead already passed, bounded so a
                // long stall can never block the UI thread.
                let mut skipped = 0;
                while state.next_index < target && skipped < 12 {
                    if state.stream.try_next_frame().is_none() {
                        break;
                    }
                    state.next_index += 1;
                    skipped += 1;
                }
                skipped_frames = u64::try_from(skipped).unwrap_or(u64::MAX);
                let next = if state.next_index == target {
                    state.stream.try_next_frame()
                } else {
                    None
                };
                if next.is_some() {
                    state.next_index += 1;
                } else {
                    // Only consume a stream error when no frame was
                    // handed out this pump, so a failure arriving with
                    // buffered frames surfaces on the next empty pump.
                    stream_error = state.stream.take_stream_error();
                }
                next
            }
        };
        if skipped_frames > 0 {
            self.diag_frames_skipped = self.diag_frames_skipped.saturating_add(skipped_frames);
        }
        if restart {
            self.diag_stream_restarts = self.diag_stream_restarts.saturating_add(1);
            self.video_stream = None;
            self.video_stream_key = None;
            // Start the replacement immediately instead of waiting a tick.
            if !self.preview_decode_pending {
                self.request_preview_decode_with(&frame, cx);
            }
            return;
        }
        if popped.is_none()
            && let Some(error) = stream_error
        {
            // The native reader thread died: surface the cause once,
            // drop the dead stream, and reopen through the single-frame
            // decode path (which names its own engine in any error).
            self.status = format!("Video stream failed: {error}");
            self.diag_stream_restarts = self.diag_stream_restarts.saturating_add(1);
            self.video_stream = None;
            self.video_stream_key = None;
            if !self.preview_decode_pending {
                self.request_preview_decode_with(&frame, cx);
            }
            return;
        }
        let Some(decoded) = popped else {
            // Buffer underrun (ffmpeg still starting or slower than real
            // time): hold the previous frame. Spawning a per-frame ffmpeg
            // here is exactly what used to turn a hitch into stutter.
            self.diag_buffer_underruns = self.diag_buffer_underruns.saturating_add(1);
            return;
        };
        let layer_view = frame
            .layers
            .iter()
            .find(|layer| layer.status == LayerStatus::Ready);
        let (reveal, offset, grade) = layer_view.map_or(
            (None, [0.0, 0.0], vicut_core::ColorGrade::default()),
            |layer| (layer.reveal, layer.offset, layer.grade),
        );
        self.install_stream_frame(
            decoded,
            tick,
            opacity,
            reveal,
            offset,
            grade,
            frame.grade,
            cx,
        );
    }
}
