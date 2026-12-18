use super::*;

/// Sequential-stream frame index for `tick`, relative to the stream's
/// open tick. Rounding keeps fractional process frame rates (29.97,
/// 23.976) aligned frame-for-frame with the playhead grid.
/// Copy a core color grade into the media engine's mirror type.
fn media_grade(grade: &vicut_core::ColorGrade) -> vicut_media::ColorGrade {
    vicut_media::ColorGrade {
        exposure: grade.exposure,
        brightness: grade.brightness,
        contrast: grade.contrast,
        saturation: grade.saturation,
        temperature: grade.temperature,
        highlights: grade.highlights,
        shadows: grade.shadows,
        whites: grade.whites,
        blacks: grade.blacks,
        vibrance: grade.vibrance,
        tint: grade.tint,
    }
}

pub(super) fn stream_frame_index(open_tick: i64, tick: i64, ticks_per_frame: i64) -> u64 {
    let tpf = ticks_per_frame.max(1) as f64;
    (((tick - open_tick) as f64) / tpf)
        .round()
        .clamp(0.0, u64::MAX as f64) as u64
}

impl EditorState {
    /// Convert one decoded BGRA frame into a GPUI `RenderImage`. GPUI stores
    /// frames as BGRA internally, so the decoder's bytes pass through
    /// unchanged (no channel swap).
    fn decoded_to_image(frame: vicut_media::DecodedFrame) -> Option<Arc<RenderImage>> {
        let buffer = ImageBuffer::from_raw(frame.width, frame.height, frame.bgra)?;
        Some(Arc::new(RenderImage::new(vec![ImageFrame::new(buffer)])))
    }

    /// Draw video scopes (RGB histogram, luma waveform, vectorscope) into
    /// one 256x192 image for the preview scopes panel. Pure CPU drawing
    /// from the compositor's bins; called only when the scopes Arc
    /// changes, never per render().
    fn scopes_to_image(scopes: &vicut_engine_api::Scopes) -> Option<Arc<RenderImage>> {
        const W: u32 = 256;
        const H: u32 = 192;
        let mut buffer = ImageBuffer::from_pixel(W, H, image::Rgba([16, 18, 30, 255]));
        let mut plot = |x: u32, y: u32, color: [u8; 3]| {
            if x < W && y < H {
                buffer.put_pixel(x, y, image::Rgba([color[0], color[1], color[2], 255]));
            }
        };
        // RGB histogram: columns of 1 px, shared peak, baseline y=72.
        let peak = scopes
            .rgb_hist
            .iter()
            .flatten()
            .copied()
            .max()
            .unwrap_or(1)
            .max(1) as f32;
        let channel_colors: [[u8; 3]; 3] = [[239, 68, 68], [34, 197, 94], [59, 130, 246]];
        for x in 0..256u32 {
            for (ch, color) in channel_colors.iter().enumerate() {
                let value = scopes.rgb_hist[ch][x as usize] as f32 / peak;
                let bar = (value * 56.0).round() as i64;
                for dy in 0..bar {
                    plot(x, (72 - dy) as u32, *color);
                }
            }
        }
        // Luma waveform: 64 luma columns x 64 bands, intensity by count.
        for col in 0..64u32 {
            for band in 0..64u32 {
                let count = scopes.waveform[col as usize][band as usize];
                if count == 0 {
                    continue;
                }
                let shade = (220.0 * (count as f32).sqrt() / 16.0).clamp(40.0, 220.0) as u8;
                plot(4 + col, 80 + (63 - band), [shade, shade, shade]);
            }
        }
        // Vectorscope: 64x64 bins centered in the right third.
        for u in 0..64u32 {
            for v in 0..64u32 {
                let count = scopes.vectorscope[u as usize][v as usize];
                if count == 0 {
                    continue;
                }
                let shade = (220.0 * (count as f32).sqrt() / 16.0).clamp(40.0, 220.0) as u8;
                plot(164 + u, 80 + (63 - v), [shade, shade, 255]);
            }
        }
        Some(Arc::new(RenderImage::new(vec![ImageFrame::new(buffer)])))
    }

    /// Fold a background-decoded thumbnail into the asset table. Display-only
    /// (bin preview): deliberately does NOT bump `rev`, which keys the
    /// decoded preview composite on `(playhead, rev)` — thumbnails don't affect it.
    pub fn apply_thumbnail_result(
        &mut self,
        asset_id: &str,
        frame: vicut_media::DecodedFrame,
    ) -> bool {
        let Some(image) = Self::decoded_to_image(frame) else {
            return false;
        };
        let Some(asset) = self.assets.iter_mut().find(|a| a.id == asset_id) else {
            return false;
        };
        asset.thumbnail = Some(image);
        true
    }

    /// Fold background-decoded waveform peaks into the asset table.
    /// Display-only (timeline strips); no `rev` bump, see above.
    pub fn apply_waveform_result(&mut self, asset_id: &str, peaks: Vec<f32>) -> bool {
        let Some(asset) = self.assets.iter_mut().find(|a| a.id == asset_id) else {
            return false;
        };
        asset.waveform = Some(peaks);
        true
    }

    // -- preview + export -------------------------------------------------------

    #[must_use]
    pub fn preview_frame(&self) -> PreviewFrame {
        compose_preview(
            &self.project,
            &self.assets,
            MediaTime::from_ticks(self.timeline.playhead_ticks),
        )
    }

    /// `(playhead, rev)` needing a fresh decode, when a ready layer exists
    /// and no decode is already in flight for it. `None` while pending,
    /// when the current image already matches, or nothing is ready.
    #[must_use]
    pub fn preview_decode_key(&self) -> Option<(i64, u64)> {
        let frame = self.preview_frame();
        self.preview_decode_key_for(&frame)
    }

    pub(super) fn preview_decode_key_for(&self, frame: &PreviewFrame) -> Option<(i64, u64)> {
        if self.preview_decode_pending {
            return None;
        }
        let key = (self.timeline.playhead_ticks, self.rev);
        if let Some((err_tick, err_rev, _)) = &self.preview_error
            && *err_tick == key.0
            && *err_rev == key.1
        {
            return None;
        }
        if let Some((tick, rev, _)) = &self.preview_image {
            if *tick == key.0 && *rev == key.1 {
                return None;
            }
            // While playing, a single-frame decode lands tens of
            // milliseconds late, so the last image stays acceptable for
            // one frame — never for 0.3s, which throttled playback to
            // ~3 preview updates per second (the stutter users saw).
            let one_frame = self.project.fps.ticks_per_frame().max(1);
            if self.playing && *rev == key.1 && (key.0 - *tick).abs() <= one_frame {
                return None;
            }
        }
        if self.playing {
            // A valid sequential stream feeds this playhead directly from
            // the playback pump; never spawn a competing per-frame decode.
            if let Some((path, source_tick, _)) = self.stream_candidate(frame)
                && self.stream_is_current(&path, self.timeline.playhead_ticks, source_tick)
            {
                return None;
            }
        }
        frame
            .layers
            .iter()
            .any(|layer| layer.status == LayerStatus::Ready && layer.path.is_some())
            .then_some(key)
    }

    /// Preview canvas: project aspect, longest edge capped by the
    /// Settings > Performance preview resolution, even dimensions
    /// (never upscale).
    fn preview_canvas_size(&self) -> (u32, u32) {
        let project = &self.project;
        let (w, h) = if project.width == 0 || project.height == 0 {
            (1920, 1080)
        } else {
            (project.width, project.height)
        };
        let cap = self.settings.preview_max_width(w.max(h)) as f64;
        let scale = (cap / w.max(h) as f64).min(1.0);
        let even = |v: u32| ((v / 2) * 2).max(2);
        (
            even((w as f64 * scale).round() as u32),
            even((h as f64 * scale).round() as u32),
        )
    }

    /// (path, source tick, opacity) of the single ready layer eligible for
    /// the sequential playback stream, when playing: exactly one ready
    /// layer whose clip is plain (speed 1, no time map, no multicam or
    /// compound) so source time advances 1:1 with the playhead and stream
    /// frame indices map linearly to ticks. Everything else (paused
    /// scrubbing, multi-layer, retimed) keeps single-frame decode + LRU
    /// cache.
    /// Resolve the preview decode path for `original`: if a completed
    /// proxy exists on disk, return it so playback/scrubbing stays fast;
    /// export always uses the original asset path.
    pub(super) fn preview_media_path(&self, original: &Path) -> PathBuf {
        if let Some(manager) = &self.proxy_manager
            && let Some(proxy) = manager.proxy_for(original)
            && proxy.exists()
        {
            return proxy;
        }
        original.to_path_buf()
    }

    pub(super) fn stream_candidate(&self, frame: &PreviewFrame) -> Option<(PathBuf, i64, f32)> {
        if !self.playing {
            return None;
        }
        let mut ready = frame
            .layers
            .iter()
            .filter(|layer| layer.status == LayerStatus::Ready && layer.path.is_some());
        let layer = ready.next()?;
        if ready.next().is_some() {
            return None;
        }
        let clip = [&self.project.tracks.main]
            .into_iter()
            .chain(self.project.tracks.overlay.iter())
            .chain(self.project.tracks.audio.iter())
            .flat_map(|t| t.clips.iter())
            .find(|c| c.id == layer.clip_id)?;
        let t = &layer.transform;
        let has_transform = t.pos_x != 0.0
            || t.pos_y != 0.0
            || (t.scale_x - 1.0).abs() > 1e-5
            || (t.scale_y - 1.0).abs() > 1e-5
            || t.rotation_deg != 0.0
            || t.crop_left != 0.0
            || t.crop_top != 0.0
            || t.crop_right != 0.0
            || t.crop_bottom != 0.0
            || t.flip_h
            || t.flip_v
            || t.corner_radius_px != 0.0
            || t.shadow.is_some();
        if clip.speed != 1.0
            || clip.time_map != vicut_core::ClipTimeMap::default()
            || clip.multicam.is_some()
            || clip.compound.is_some()
            || layer.blend != vicut_core::BlendMode::Normal
            || has_transform
            || layer.mask.is_some()
            || layer.chroma.is_some()
            || layer.lut.is_some()
            || layer.transition.is_some()
        {
            return None;
        }
        let orig_path = layer.path.as_ref()?;
        Some((
            self.preview_media_path(orig_path),
            layer.source_ticks,
            layer.opacity,
        ))
    }

    /// True when the open stream still maps 1:1 onto this candidate: same
    /// file and revision, playhead at/after its open tick, source time
    /// advancing by exactly the elapsed playhead time (no cut to another
    /// part of the same file, no retime), and the reader still alive.
    pub(super) fn stream_is_current(&self, path: &Path, tick: i64, source_tick: i64) -> bool {
        let (Some(state), Some(key)) = (&self.video_stream, &self.video_stream_key) else {
            return false;
        };
        if key.path != path || key.rev != self.rev || tick < key.tick {
            return false;
        }
        if state.lock().map(|s| s.stream.is_finished()).unwrap_or(true) {
            return false;
        }
        let tpf = self.project.fps.ticks_per_frame().max(1);
        let expected = key.source_tick.saturating_add(tick - key.tick);
        (source_tick - expected).abs() <= tpf
    }

    /// True when the monitor is not already showing a frame for (or
    /// within one frame of) the playhead.
    pub(super) fn preview_needs_frame(&self) -> bool {
        if self.preview_decode_pending {
            return false;
        }
        let tick = self.timeline.playhead_ticks;
        match &self.preview_image {
            Some((image_tick, rev, _)) => {
                *rev != self.rev
                    || (tick - *image_tick).abs() > self.project.fps.ticks_per_frame().max(1)
            }
            None => true,
        }
    }

    /// Queue one streamed frame for display: opaque full-canvas frames
    /// skip the per-pixel composite entirely; letterboxed/faded/graded
    /// frames blend synchronously (cheap at preview resolution). The
    /// clip grade applies to the raw frame before compositing and the
    /// adjustment grade to the composited canvas, mirroring export.
    pub(super) fn install_stream_frame(
        &mut self,
        mut decoded: vicut_media::DecodedFrame,
        tick: i64,
        opacity: f32,
        reveal: Option<[f32; 4]>,
        offset: [f32; 2],
        grade: vicut_core::ColorGrade,
        adjustment: vicut_core::ColorGrade,
        cx: &mut Context<Self>,
    ) {
        self.diag_frames_presented = self.diag_frames_presented.saturating_add(1);
        let media_clip_grade = media_grade(&grade);
        let (canvas_w, canvas_h) = self.preview_canvas_size();
        let pass_through = reveal.is_none()
            && offset == [0.0, 0.0]
            && opacity >= 0.999
            && media_clip_grade.is_identity()
            && adjustment.is_identity();
        if decoded.width == canvas_w && decoded.height == canvas_h && pass_through {
            self.preview_canvas_size = (decoded.width, decoded.height);
            match Self::decoded_to_image(decoded) {
                Some(image) => {
                    if let Some(old) = self.preview_image.replace((tick, self.rev, image)) {
                        self.prev_frames_to_drop.push(old.2);
                    }
                    self.preview_error = None;
                }
                None => {
                    self.status = "Preview frame had unexpected dimensions.".to_string();
                }
            }
            return;
        }
        // Offload CPU grading and compositing off the UI thread so playback stays fluid.
        let background = self.preview_background_hex();
        let rev = self.rev;
        let media_adj = media_grade(&adjustment);
        let task = cx.background_executor().spawn(async move {
            if !media_clip_grade.is_identity() {
                vicut_media::apply_color_grade(&mut decoded, &media_clip_grade);
            }
            let mut frame = if decoded.width == canvas_w
                && decoded.height == canvas_h
                && reveal.is_none()
                && offset == [0.0, 0.0]
                && opacity >= 0.999
            {
                decoded
            } else {
                let mut layer =
                    vicut_media::CompositeLayer::new(&decoded, opacity.clamp(0.0, 1.0), 0);
                if let Some(rect) = reveal {
                    layer = layer.with_reveal(rect);
                }
                layer = layer.with_offset(offset[0], offset[1]);
                vicut_media::composite_layers(canvas_w, canvas_h, &background, &[layer])
                    .map_err(|e| format!("Preview composite failed: {e}"))?
            };
            if !media_adj.is_identity() {
                vicut_media::apply_color_grade(&mut frame, &media_adj);
            }
            Ok::<vicut_media::DecodedFrame, String>(frame)
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                if this.rev != rev || this.timeline.playhead_ticks < tick {
                    return;
                }
                match result {
                    Ok(frame) => {
                        this.preview_canvas_size = (frame.width, frame.height);
                        if let Some(image) = Self::decoded_to_image(frame) {
                            if let Some(old) = this.preview_image.replace((tick, rev, image)) {
                                this.prev_frames_to_drop.push(old.2);
                            }
                            this.preview_error = None;
                            cx.notify();
                        }
                    }
                    Err(err) => {
                        this.status = err;
                    }
                }
            });
        })
        .detach();
    }

    /// Flat background color behind preview layers (gradients use their
    /// start color; capture/export own the real gradient render).
    fn preview_background_hex(&self) -> String {
        match &self.project.background {
            Some(vicut_core::Background::Color(hex)) => hex.clone(),
            Some(vicut_core::Background::Gradient { from, .. }) => from.clone(),
            None => "000000".to_string(),
        }
    }

    /// Coalesced background decode + composite of every ready layer at the
    /// playhead (each layer served by the shared frame cache when possible).
    /// Never decodes on the UI thread or inside `render()`; stale results
    /// (playhead/`rev` moved meanwhile) are discarded on arrival.
    pub fn request_preview_decode(&mut self, cx: &mut Context<Self>) {
        let frame = self.preview_frame();
        self.request_preview_decode_with(&frame, cx);
    }

    pub(super) fn request_preview_decode_with(
        &mut self,
        frame: &PreviewFrame,
        cx: &mut Context<Self>,
    ) {
        let Some((tick, rev)) = self.preview_decode_key_for(frame) else {
            if !self.preview_decode_pending
                && self.preview_image.is_some()
                && !frame
                    .layers
                    .iter()
                    .any(|l| l.status == LayerStatus::Ready && l.path.is_some())
            {
                if let Some(old) = self.preview_image.take() {
                    self.prev_frames_to_drop.push(old.2);
                }
                self.preview_error = None;
            }
            return;
        };
        // Single plain layer while playing: open the sequential stream in
        // the background (the playback pump consumes it from the next
        // frame). This async path only ever single-frame decodes, so it
        // can never race the pump for stream frames.
        let stream_candidate = self.stream_candidate(frame);
        // Never spawn a second decoder for the same playback: a stream that
        // already exists is either current (preview_decode_key returned
        // None) or about to be replaced by the pump after its own seek.
        // Opening a duplicate here used to leave two ffmpeg children
        // fighting for CPU while the preview fell behind — one underrun
        // could snowball into a multi-second stutter cycle.
        let want_open_stream = stream_candidate.is_some() && self.video_stream.is_none();
        let stream_bins = if want_open_stream {
            self.media_binaries().ok()
        } else {
            None
        };
        // Ready layers (bottom→top) cloned whole: the background pass
        // builds engine composite layers from them (transform, grade,
        // mask, chroma, LUT, transition all ride along).
        let layers: Vec<_> = frame
            .layers
            .iter()
            .filter(|layer| layer.status == LayerStatus::Ready)
            .filter(|layer| layer.path.is_some())
            .cloned()
            .map(|mut layer| {
                if let Some(ref p) = layer.path {
                    layer.path = Some(self.preview_media_path(p));
                }
                layer
            })
            .collect();
        let adjustment = frame.grade;
        if layers.is_empty() {
            if let Some(old) = self.preview_image.take() {
                self.prev_frames_to_drop.push(old.2);
            }
            self.preview_error = None;
            return;
        }
        let (canvas_w, canvas_h) = self.preview_canvas_size();
        let background_hex = self.preview_background_hex();
        let native_enabled = self.settings.native_decode_enabled();
        if self.preview_source.is_none() {
            let hw_accel = self.settings.hw_accel != "off";
            match self.media_binaries() {
                Ok(bins) => {
                    self.preview_source = Some(Arc::new(Mutex::new(
                        AutoFrameSource::new_with_hw_accel(bins, hw_accel, native_enabled),
                    )));
                }
                Err(_) if native_enabled => {
                    // Native-only: Media Foundation needs no FFmpeg binaries.
                    self.preview_source =
                        Some(Arc::new(Mutex::new(AutoFrameSource::native_only(hw_accel))));
                }
                Err(err) => {
                    self.status = format!("Preview unavailable: {err}");
                    return;
                }
            }
        }
        let Some(source) = self.preview_source.clone() else {
            return;
        };
        let cache = Arc::clone(&self.preview_cache);
        self.preview_decode_pending = true;
        // Decode width derived from the longest-edge cap so portrait
        // projects do not decode ~1.8x the pixels the canvas displays.
        let longest = self.project.width.max(self.project.height).max(1);
        let edge_cap = self.settings.preview_max_width(longest);
        let max_w = ((u64::from(edge_cap) * u64::from(self.project.width)) / u64::from(longest))
            .clamp(2, u64::from(u32::MAX)) as u32;
        let fps_num = self.project.fps.numerator;
        let fps_den = self.project.fps.denominator;
        let stream_hw_accel = self.settings.hw_accel != "off";
        let gpu_enabled = self.settings.gpu_enabled();
        let scopes_on = self.settings.scopes_enabled;
        let gpu_cell = Arc::clone(&self.gpu_compositor);
        let bg: gpui::Task<
            Result<
                (
                    vicut_media::DecodedFrame,
                    Option<String>,
                    Option<Arc<Mutex<StreamState>>>,
                    String,
                    Option<Arc<vicut_engine_api::Scopes>>,
                ),
                String,
            >,
        > = cx.background_executor().spawn(async move {
            // Open the sequential stream once (handed to the
            // foreground to store for later ticks). When it opens, its
            // first frame IS this tick's preview: no second ffmpeg is
            // spawned to decode the same instant (that duplicate used to
            // fight the stream for CPU at every open).
            let mut opened_stream: Option<Arc<Mutex<StreamState>>> = None;
            let mut stream_first_frame: Option<vicut_media::DecodedFrame> = None;
            if want_open_stream {
                let Some(layer0) = layers.first() else {
                    return Err("no preview layers".to_string());
                };
                let Some(path0) = &layer0.path else {
                    return Err("preview layer has no path".to_string());
                };
                let source_tick0 = layer0.source_ticks;
                // Native Media Foundation first; FFmpeg only as explicit
                // fallback (open_playback_stream chains both reasons; a
                // failure here still falls through to the single-frame
                // AutoFrameSource decode below, which surfaces its error).
                if let Ok(mut stream) = open_playback_stream(
                    stream_bins.as_ref(),
                    path0.as_path(),
                    source_tick0,
                    max_w,
                    fps_num,
                    fps_den,
                    stream_hw_accel,
                    native_enabled,
                ) {
                    // Wait briefly for the first frame (seek + keyframe
                    // decode). On timeout the stream stays open and the
                    // regular single-frame decode below fills this tick.
                    let first = stream.next_frame_timeout(Duration::from_millis(1_200));
                    let next_index = if first.is_some() { 1 } else { 0 };
                    opened_stream = Some(Arc::new(Mutex::new(StreamState { stream, next_index })));
                    stream_first_frame = first;
                }
            }
            let mut decoded_frames: Vec<vicut_media::DecodedFrame> =
                Vec::with_capacity(layers.len());
            // Layers that actually produced a frame, in decode order;
            // zipped with `decoded_frames` when building engine layers.
            let mut served: Vec<&PreviewLayer> = Vec::with_capacity(layers.len());
            let mut errors: Vec<String> = Vec::new();
            for layer in &layers {
                if let Some(frame) = stream_first_frame.take() {
                    // Single-layer stream case: use the stream's own
                    // first frame (already decoded, no extra process).
                    // Colour grading now happens inside the compositor
                    // (layer.grade), never as a CPU pre-pass here.
                    decoded_frames.push(frame);
                    served.push(layer);
                    continue;
                }
                let Some(path) = &layer.path else {
                    continue;
                };
                let source_tick = layer.source_ticks;
                let key = FrameKey::new(path.as_path(), source_tick, max_w);
                let cached = cache
                    .lock()
                    .ok()
                    .and_then(|mut guard| guard.get(&key).cloned());
                let decoded = match cached {
                    Some(hit) => Some(hit),
                    None => {
                        let mut decoder = match source.lock() {
                            Ok(guard) => guard,
                            Err(_) => {
                                errors.push(format!("{}: decoder unavailable", path.display()));
                                continue;
                            }
                        };
                        match FrameSource::frame_at(&mut *decoder, path, source_tick, Some(max_w)) {
                            Ok(frame) => {
                                if let Ok(mut guard) = cache.lock() {
                                    guard.put(key, frame.clone());
                                }
                                Some(frame)
                            }
                            Err(err) => {
                                errors.push(format!("{}: {err}", path.display()));
                                None
                            }
                        }
                    }
                };
                if let Some(frame) = decoded {
                    decoded_frames.push(frame);
                    served.push(layer);
                }
            }
            if decoded_frames.is_empty() {
                let reason = if errors.is_empty() {
                    "no preview layer could be decoded".to_string()
                } else {
                    errors.join("; ")
                };
                return Err(reason);
            }
            let canvas = vicut_engine_api::CanvasSize::new(canvas_w, canvas_h)
                .map_err(|err| err.to_string())?;
            let (bg_r, bg_g, bg_b) = {
                // Project matte is validated at load; malformed hex falls
                // back to black rather than failing the frame.
                let hex = background_hex.strip_prefix('#').unwrap_or(&background_hex);
                let byte = |i: usize| {
                    u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0)
                };
                if hex.len() == 6 {
                    (byte(0), byte(2), byte(4))
                } else {
                    (0, 0, 0)
                }
            };
            let composed: Result<
                (
                    vicut_engine_api::VideoFrame,
                    String,
                    Option<Arc<vicut_engine_api::Scopes>>,
                ),
                String,
            > = (|| -> Result<_, vicut_engine_api::EngineError> {
                let mut bg_bytes = vec![0u8; (canvas_w as usize) * (canvas_h as usize) * 4];
                if bg_r == 0 && bg_g == 0 && bg_b == 0 {
                    // Black matte: buffer is already zeroed; set alpha only.
                    for px in bg_bytes.chunks_exact_mut(4) {
                        px[3] = 255;
                    }
                } else {
                    for px in bg_bytes.chunks_exact_mut(4) {
                        px[0] = bg_b;
                        px[1] = bg_g;
                        px[2] = bg_r;
                        px[3] = 255;
                    }
                }
                let bg_frame = vicut_engine_api::VideoFrame::new(
                    canvas_w,
                    canvas_h,
                    vicut_core::MediaTime(0),
                    bg_bytes,
                )?;
                let mut engine_layers = vec![vicut_engine_api::CompositeLayer::new(
                    bg_frame,
                    vicut_core::BlendMode::Normal,
                    1.0,
                )?];
                for (frame, layer) in decoded_frames.into_iter().zip(served.iter()) {
                    let video = vicut_engine_api::VideoFrame::new(
                        frame.width,
                        frame.height,
                        vicut_core::MediaTime(layer.source_ticks),
                        frame.bgra,
                    )?;
                    let mut engine_layer =
                        vicut_engine_api::CompositeLayer::new(video, layer.blend, layer.opacity)?;
                    engine_layer = engine_layer.with_transform(layer.transform.clone())?;
                    engine_layer = engine_layer.with_grade(layer.grade)?;
                    if let Some(mask) = &layer.mask {
                        engine_layer = engine_layer.with_mask(mask.clone())?;
                    }
                    if let Some(chroma) = &layer.chroma {
                        engine_layer = engine_layer.with_chroma(chroma.clone())?;
                    }
                    if let Some(lut) = &layer.lut {
                        engine_layer = engine_layer.with_lut(Arc::clone(lut))?;
                    }
                    if let Some(transition) = &layer.transition {
                        engine_layer = engine_layer.with_transition(transition.clone())?;
                    }
                    engine_layers.push(engine_layer);
                }
                let at = vicut_core::MediaTime(0);
                let gpu = gpu_cell.get_or_init(|| {
                    if gpu_enabled {
                        vicut_gpu::WgpuCompositor::new()
                            .map(Arc::new)
                            .map_err(|err| err.to_string())
                    } else {
                        Err("GPU acceleration is off in Settings".to_string())
                    }
                });
                match gpu {
                    Ok(wgpu) if scopes_on => {
                        let (frame, scopes) =
                            wgpu.composite_with_scopes(&engine_layers, canvas, at, &adjustment)?;
                        Ok((
                            frame,
                            format!("wgpu ({})", wgpu.backend_label()),
                            Some(Arc::new(scopes)),
                        ))
                    }
                    Ok(wgpu) => Ok((
                        vicut_engine_api::Compositor::composite_with_adjustment(
                            wgpu.as_ref(),
                            &engine_layers,
                            canvas,
                            at,
                            &adjustment,
                        )?,
                        format!("wgpu ({})", wgpu.backend_label()),
                        None,
                    )),
                    Err(reason) if scopes_on => {
                        let reference = vicut_gpu::ReferenceCompositor;
                        let (frame, scopes) = reference.composite_with_scopes(
                            &engine_layers,
                            canvas,
                            at,
                            &adjustment,
                        )?;
                        Ok((
                            frame,
                            format!("Reference (CPU) — GPU unavailable: {reason}"),
                            Some(Arc::new(scopes)),
                        ))
                    }
                    Err(reason) => {
                        let reference = vicut_gpu::ReferenceCompositor;
                        Ok((
                            vicut_engine_api::Compositor::composite_with_adjustment(
                                &reference,
                                &engine_layers,
                                canvas,
                                at,
                                &adjustment,
                            )?,
                            format!("Reference (CPU) — GPU unavailable: {reason}"),
                            None,
                        ))
                    }
                }
            })()
            .map_err(|err| err.to_string());
            let (video, gpu_label, scopes_out) = composed?;
            let frame = vicut_media::DecodedFrame {
                width: video.width,
                height: video.height,
                bgra: video.bgra,
            };
            let warning = if errors.is_empty() {
                None
            } else {
                Some(format!(
                    "{} layer(s) failed to decode: {}",
                    errors.len(),
                    errors.join("; ")
                ))
            };
            Ok((frame, warning, opened_stream, gpu_label, scopes_out))
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = bg.await;
            weak.update(cx, |editor, cx| {
                editor.preview_decode_pending = false;
                // Display-only: name the decoder serving previews. A
                // contended lock keeps the previous label until the next
                // frame (decode errors themselves surface below).
                if let Some(source) = &editor.preview_source
                    && let Ok(decoder) = source.try_lock()
                {
                    editor.decode_engine_active = decoder.engine_detail();
                }
                if editor.rev == rev {
                    match result {
                        Ok((decoded, warning, new_stream, gpu_label, scopes_out)) => {
                            editor.gpu_engine_active = gpu_label;
                            if let Some(scopes) = scopes_out {
                                let key = Arc::as_ptr(&scopes) as usize;
                                let stale = editor
                                    .scopes_image_cache
                                    .as_ref()
                                    .map(|(known, _)| *known != key)
                                    .unwrap_or(true);
                                editor.scopes = Some(scopes);
                                if stale {
                                    let drawn =
                                        editor.scopes.as_deref().and_then(Self::scopes_to_image);
                                    if let Some(img) = drawn
                                        && let Some(old) =
                                            editor.scopes_image_cache.replace((key, img))
                                    {
                                        editor.prev_frames_to_drop.push(old.1);
                                    }
                                }
                            }
                            if editor.timeline.playhead_ticks == tick || editor.playing {
                                editor.preview_canvas_size = (decoded.width, decoded.height);
                                match Self::decoded_to_image(decoded) {
                                    Some(image) => {
                                        if let Some(old) =
                                            editor.preview_image.replace((tick, rev, image))
                                        {
                                            editor.prev_frames_to_drop.push(old.2);
                                        }
                                        if let Some(warning) = warning {
                                            editor.status = warning;
                                        }
                                    }
                                    None => {
                                        let message =
                                            "decoded frame had unexpected dimensions".to_string();
                                        editor.preview_error = Some((tick, rev, message.clone()));
                                        editor.status = format!("Preview decode failed: {message}");
                                    }
                                }
                                if let Some(new_stream) = new_stream
                                    && let Some((path, source_tick, _)) = &stream_candidate
                                {
                                    editor.video_stream = Some(new_stream);
                                    editor.video_stream_key = Some(StreamKey {
                                        path: path.clone(),
                                        tick,
                                        source_tick: *source_tick,
                                        rev,
                                    });
                                }
                            }
                        }
                        Err(message) => {
                            editor.preview_error = Some((tick, rev, message.clone()));
                            editor.status = format!("Preview decode failed: {message}");
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
