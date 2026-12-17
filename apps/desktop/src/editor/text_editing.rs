use super::*;

/// Text preset inserted by the Browser Text tab (core style presets with
/// starter copy the Inspector cycler can rotate through).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextPresetKind {
    Title,
    LowerThird,
    Subtitle,
}

impl TextPresetKind {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            TextPresetKind::Title => "Title",
            TextPresetKind::LowerThird => "Lower Third",
            TextPresetKind::Subtitle => "Subtitle",
        }
    }
}

/// Which fixed TextInput a commit/cancel belongs to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TextSubmitTarget {
    ProjectName,
    MarkerLabel(String),
    TextClip { track: String, clip: String },
    Palette,
    Scrub(ScrubTarget),
}

impl EditorState {
    // -- Phase 3: text inputs, transactions, scrub/gizmo drags --------------

    /// Create one fixed TextInput whose submit/cancel handlers read the
    /// editor's current `text_target` at commit time (inputs are
    /// retargeted on focus, so handlers must stay dynamic).
    pub(super) fn make_text_input(
        cx: &mut Context<Self>,
        placeholder: &'static str,
    ) -> gpui::Entity<TextInput> {
        let input = cx.new(|cx| TextInput::new(cx, placeholder));
        let submit = Rc::new(move |text: &str, app: &mut gpui::App| {
            let text = text.to_string();
            let editor = app.global::<crate::ActiveEditor>().0.clone();
            editor.update(app, |e, cx| {
                let target = e.text_target.clone();
                e.submit_text_input(&target, &text);
                cx.notify();
            });
        });
        let cancel = Rc::new(move |app: &mut gpui::App| {
            let editor = app.global::<crate::ActiveEditor>().0.clone();
            editor.update(app, |e, cx| {
                let was_palette = matches!(e.text_target, TextSubmitTarget::Palette);
                e.text_input_focused = false;
                e.palette_input_focused = false;
                if was_palette {
                    e.show_palette = false;
                }
                cx.notify();
            });
        });
        input.update(cx, |input, _cx| input.set_handlers(submit, cancel));
        input
    }

    /// Focus one fixed text input for `target`, synced to its current
    /// value. Callers own a `Window` (panel mouse handlers, shell).
    pub fn focus_text_input(
        &mut self,
        target: &TextSubmitTarget,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.text_target = target.clone();
        let (input, content): (gpui::Entity<TextInput>, String) = match target {
            TextSubmitTarget::ProjectName => {
                (self.project_name_input.clone(), self.project.name.clone())
            }
            TextSubmitTarget::MarkerLabel(id) => (
                self.marker_label_input.clone(),
                self.project
                    .markers
                    .iter()
                    .find(|m| &m.id == id)
                    .map(|m| m.name.clone())
                    .unwrap_or_default(),
            ),
            TextSubmitTarget::TextClip { track, clip } => (
                self.text_clip_input.clone(),
                self.clip_ref(track, clip)
                    .and_then(|c| c.text.as_ref())
                    .map(|t| t.text.clone())
                    .unwrap_or_default(),
            ),
            TextSubmitTarget::Palette => (self.palette_input.clone(), String::new()),
            TextSubmitTarget::Scrub(scrub) => (
                self.scrub_input.clone(),
                self.scrub_value(scrub)
                    .map(|v| format!("{v:.4}"))
                    .unwrap_or_default(),
            ),
        };
        input.update(cx, |input, cx| input.set_content(&content, cx));
        window.focus(&input.focus_handle(cx));
        self.text_input_focused = true;
        if matches!(target, TextSubmitTarget::Palette) {
            self.palette_input_focused = true;
        }
        cx.notify();
    }

    /// Focus the command-palette search input (shell pending-focus path).
    pub fn focus_palette_input(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.focus_text_input(&TextSubmitTarget::Palette, window, cx);
    }

    /// Palette search text (live, read from the input entity by the shell).
    pub fn palette_query(&self, cx: &gpui::App) -> String {
        self.palette_input.read(cx).content_str().to_string()
    }

    pub fn project_name_input(&self) -> gpui::Entity<TextInput> {
        self.project_name_input.clone()
    }

    pub fn scrub_input(&self) -> gpui::Entity<TextInput> {
        self.scrub_input.clone()
    }

    pub fn text_target(&self) -> &TextSubmitTarget {
        &self.text_target
    }

    pub fn marker_label_input(&self) -> gpui::Entity<TextInput> {
        self.marker_label_input.clone()
    }

    pub fn text_clip_input(&self) -> gpui::Entity<TextInput> {
        self.text_clip_input.clone()
    }

    pub fn palette_input(&self) -> gpui::Entity<TextInput> {
        self.palette_input.clone()
    }

    /// Apply a TextInput commit for the current target (Enter key or a
    /// panel-side submit). Every failure surfaces in the status line.
    pub fn submit_text_input(&mut self, target: &TextSubmitTarget, text: &str) {
        self.text_input_focused = false;
        match target {
            TextSubmitTarget::ProjectName => {
                let name = text.trim().to_string();
                if name.is_empty() {
                    self.status = "Project name cannot be empty.".to_string();
                    return;
                }
                let saved_future = self.checkpoint();
                let old_name = std::mem::replace(&mut self.project.name, name);
                match self.project.validate() {
                    Ok(()) => {
                        self.dirty = true;
                        self.status = "Project renamed.".to_string();
                    }
                    Err(err) => {
                        self.project.name = old_name;
                        self.rollback(saved_future);
                        self.status = Self::validation_message(err);
                    }
                }
            }
            TextSubmitTarget::MarkerLabel(id) => {
                let saved_future = self.checkpoint();
                match self.project.rename_marker(id, text) {
                    Ok(()) => {
                        self.dirty = true;
                        self.status = "Marker renamed.".to_string();
                    }
                    Err(err) => {
                        self.rollback(saved_future);
                        self.status = Self::validation_message(err);
                    }
                }
                if self.editing_marker.as_deref() == Some(id.as_str()) {
                    self.editing_marker = None;
                }
            }
            TextSubmitTarget::TextClip { track, clip } => {
                let track = track.clone();
                let clip = clip.clone();
                let text = text.to_string();
                if let Err(message) =
                    self.mutate_clip(&track, &clip, "Text updated.".to_string(), move |c| {
                        match &mut c.text {
                            Some(style) => {
                                let changed = style.text != text;
                                style.text = text.clone();
                                changed
                            }
                            None => false,
                        }
                    })
                {
                    self.status = message;
                }
            }
            TextSubmitTarget::Palette => {
                self.show_palette = false;
                self.palette_input_focused = false;
            }
            TextSubmitTarget::Scrub(scrub) => match text.trim().parse::<f64>() {
                Ok(value) => {
                    if let Err(message) = self.apply_scrub_final(scrub, value) {
                        self.status = message;
                    }
                }
                Err(_) => {
                    self.status = format!("\"{text}\" is not a number.");
                }
            },
        }
        self.bump_rev();
    }

    /// Localized chrome string for the active settings locale.
    #[must_use]
    pub fn t(&self, key: vicut_text::StrKey) -> &'static str {
        vicut_text::translate(key, self.settings.locale())
    }

    /// Replace a text clip's style. Validated before journaling so an
    /// invalid style never becomes an undo step.
    pub fn set_clip_text_style(
        &mut self,
        track_id: &str,
        clip_id: &str,
        style: vicut_core::TextStyle,
    ) -> Result<(), String> {
        if !vicut_core::validate_text_style(&style) {
            return Err(
                "invalid text style (font size 8..500px, position fractions 0..1, \
                 colors as #rrggbb)"
                    .to_string(),
            );
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "Text updated.".to_string(),
            move |clip| {
                let changed = clip.text.as_ref() != Some(&style);
                clip.text = Some(style);
                changed
            },
        )
    }

    /// Rotate a text clip's copy through the starter samples (the
    /// Inspector cycles content until a free-text input exists).
    pub fn cycle_clip_text(&mut self, track_id: &str, clip_id: &str) -> Result<(), String> {
        const SAMPLES: [&str; 6] = [
            "Title text",
            "Your name — Role",
            "Subtitle text",
            "VICUT",
            "My Video",
            "Episode 1",
        ];
        let track = self
            .project
            .tracks
            .find_track(track_id)
            .ok_or_else(|| format!("track {track_id} not found"))?;
        let clip = track
            .clips
            .iter()
            .find(|c| c.id == clip_id)
            .ok_or_else(|| format!("clip {clip_id} not found"))?;
        let Some(mut style) = clip.text.clone() else {
            return Err("selected clip has no text to cycle".to_string());
        };
        let index = SAMPLES
            .iter()
            .position(|sample| *sample == style.text)
            .map_or(0, |position| (position + 1) % SAMPLES.len());
        style.text = SAMPLES[index].to_string();
        self.set_clip_text_style(track_id, clip_id, style)
    }

    /// Insert a 3-second text clip from a preset at the playhead (first
    /// overlay lane when present, else main), nudged past any clips it
    /// would overlap. One undoable step.
    pub fn insert_text_preset(&mut self, kind: TextPresetKind) -> Result<String, String> {
        self.place_text_preset(kind, None, None)
    }

    /// Insert a 3-second text clip from a preset on a specific picture
    /// `track_id` at `start_ticks`.
    pub fn insert_text_preset_at(
        &mut self,
        kind: TextPresetKind,
        track_id: &str,
        start_ticks: i64,
    ) -> Result<String, String> {
        self.place_text_preset(kind, Some(track_id), Some(start_ticks))
    }

    fn place_text_preset(
        &mut self,
        kind: TextPresetKind,
        target_track_id: Option<&str>,
        start_ticks: Option<i64>,
    ) -> Result<String, String> {
        let style = match kind {
            TextPresetKind::Title => vicut_core::title_preset("Title text"),
            TextPresetKind::LowerThird => vicut_core::lower_third_preset("Your name — Role"),
            TextPresetKind::Subtitle => vicut_core::subtitle_preset("Subtitle text"),
        };
        let track_id = if let Some(tid) = target_track_id {
            let track = self
                .project
                .tracks
                .find_track(tid)
                .ok_or_else(|| format!("unknown track: {tid}"))?;
            if track.kind == vicut_core::TrackKind::Audio {
                return Err(format!("Text cannot be placed on {}.", track.name));
            }
            tid.to_string()
        } else {
            self.project
                .tracks
                .overlay
                .first()
                .map(|track| track.id.clone())
                .unwrap_or_else(|| self.project.tracks.main.id.clone())
        };
        let duration = 360_000;
        let start = if let Some(t) = start_ticks {
            t.max(0)
        } else {
            let mut s = self.timeline.playhead_ticks.max(0);
            if let Some(track) = self.project.tracks.find_track(&track_id) {
                loop {
                    let conflict = track
                        .clips
                        .iter()
                        .find(|c| s < c.end().as_ticks() && s + duration > c.start.as_ticks());
                    match conflict {
                        Some(clip) => s = clip.end().as_ticks(),
                        None => break,
                    }
                }
            }
            s
        };
        let clip_id = self.next_id("clip");
        let name: String = style.text.chars().take(24).collect();
        let clip = vicut_core::Clip {
            id: clip_id.clone(),
            track_id,
            name,
            start: MediaTime::from_ticks(start),
            duration: MediaTime::from_ticks(duration),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            fade_in: MediaTime::ZERO,
            fade_out: MediaTime::ZERO,
            asset_id: None,
            keyframes: Vec::new(),
            effects: Vec::new(),
            transform: vicut_core::ClipTransform::default(),
            time_map: vicut_core::ClipTimeMap::default(),
            text: Some(style),
            compound: None,
            adjustment: None,
            tracking: None,
            multicam: None,
            link_group_id: None,
            color_label: None,
        };
        let saved_future = self.checkpoint();
        match self.project.add_clip(clip) {
            Ok(()) => {
                self.timeline.select(&clip_id);
                self.dirty = true;
                self.video_stream = None;
                self.video_stream_key = None;
                self.status = format!("Inserted {} text.", kind.label());
                Ok(clip_id)
            }
            Err(err) => {
                self.rollback(saved_future);
                Err(Self::validation_message(err))
            }
        }
    }
}
