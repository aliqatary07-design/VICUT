use super::*;

/// Transform fields scrub-dragged in the Inspector (Phase 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransformField {
    X,
    Y,
    Scale,
    Rotation,
    Opacity,
}

/// One numeric inspector value that can be scrub-dragged (live preview,
/// one undo checkpoint on mouse-up), reset with a right-click, or typed
/// exactly with a double-click.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ScrubTarget {
    Transform {
        track: String,
        clip: String,
        field: TransformField,
    },
    Grade {
        track: String,
        clip: String,
        field: &'static str,
    },
    Volume {
        track: String,
        clip: String,
    },
    Speed {
        track: String,
        clip: String,
    },
    TransitionDuration {
        track: String,
        at_ticks: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GizmoMode {
    Move,
    Scale,
    Rotate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaneKind {
    Browser,
    Inspector,
    Timeline,
}

impl EditorState {
    // -- drag transactions (scrub / gizmo live preview, one undo) -----------

    fn begin_drag_transaction(&mut self) {
        if self.playing {
            self.stop_audio_playback();
        }
        self.drag_base = Some((self.project.clone(), self.extras.clone()));
    }

    fn commit_drag_transaction(&mut self, status: &str) {
        if let Some(base) = self.drag_base.take() {
            self.past.push(base);
            if self.past.len() > HISTORY_CAP {
                self.past.remove(0);
            }
            self.future.clear();
            self.refresh_dirty();
            self.status = status.to_string();
        }
        self.bump_rev();
    }

    fn abort_drag_transaction(&mut self) {
        if let Some((project, extras)) = self.drag_base.take() {
            self.project = project;
            self.extras = extras;
        }
        self.bump_rev();
    }

    /// Global mouse-move forwarding (shell registers the listener);
    /// routes to the active scrub/gizmo/pane drag. `shift` is the
    /// Shift modifier (free scale / 15° rotation snap).
    pub fn drag_mouse_move(&mut self, x: f32, y: f32, shift: bool) {
        enum Job {
            Scrub {
                target: ScrubTarget,
                value: f64,
            },
            Gizmo {
                track: String,
                clip: String,
                mode: GizmoMode,
            },
            Pane {
                kind: PaneKind,
                value: f32,
            },
        }
        let job = match &self.active_drag {
            None => return,
            Some(ActiveDrag::Scrub {
                target,
                start_x,
                start_value,
            }) => Job::Scrub {
                target: target.clone(),
                value: start_value + f64::from(x - *start_x) * Self::scrub_step(target),
            },
            Some(ActiveDrag::Pane {
                kind,
                start_x,
                start_y,
                start_value,
            }) => Job::Pane {
                kind: *kind,
                value: start_value
                    + if *kind == PaneKind::Timeline {
                        y - *start_y
                    } else {
                        x - *start_x
                    },
            },
            Some(ActiveDrag::Gizmo {
                track, clip, mode, ..
            }) => Job::Gizmo {
                track: track.clone(),
                clip: clip.clone(),
                mode: *mode,
            },
        };
        match job {
            Job::Scrub { target, value } => self.scrub_apply_live(&target, value),
            Job::Pane { kind, value } => {
                match kind {
                    PaneKind::Browser => {
                        self.settings.browser_w = AppSettings::clamp_browser_w(value);
                    }
                    PaneKind::Inspector => {
                        self.settings.inspector_w = AppSettings::clamp_inspector_w(value);
                    }
                    PaneKind::Timeline => {
                        self.settings.timeline_h = AppSettings::clamp_timeline_h(value);
                    }
                }
                self.bump_rev();
            }
            Job::Gizmo { track, clip, mode } => {
                self.gizmo_apply_live(&track, &clip, mode, x, y, shift);
            }
        }
    }

    /// Global mouse-up forwarding: commit the drag as one undo step
    /// (scrub/gizmo) or persist pane sizes (settings, unjournaled).
    pub fn drag_mouse_up(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.active_drag.take() else {
            return;
        };
        match drag {
            ActiveDrag::Scrub {
                target,
                start_x: _,
                start_value,
            } => {
                let now = self.scrub_value(&target).unwrap_or(start_value);
                if (now - start_value).abs() > 1e-9 {
                    self.commit_drag_transaction("Value updated.");
                } else {
                    self.abort_drag_transaction();
                }
            }
            ActiveDrag::Gizmo { .. } => {
                let changed = self
                    .drag_base
                    .as_ref()
                    .is_some_and(|(project, _)| *project != self.project);
                if changed {
                    self.commit_drag_transaction("Transform updated.");
                } else {
                    self.abort_drag_transaction();
                }
            }
            ActiveDrag::Pane { .. } => {
                self.drag_base.take();
                if !self.settings.save() {
                    self.status = "Layout could not be saved.".to_string();
                }
            }
        }
        cx.notify();
    }

    pub fn begin_pane_resize(&mut self, kind: PaneKind, x: f32, y: f32) {
        let start_value = match kind {
            PaneKind::Browser => self.settings.browser_w,
            PaneKind::Inspector => self.settings.inspector_w,
            PaneKind::Timeline => self.settings.timeline_h,
        };
        self.active_drag = Some(ActiveDrag::Pane {
            kind,
            start_x: x,
            start_y: y,
            start_value,
        });
    }

    #[must_use]
    pub fn is_gizmo_move_dragging(&self) -> bool {
        matches!(
            self.active_drag,
            Some(ActiveDrag::Gizmo {
                mode: GizmoMode::Move,
                ..
            })
        )
    }

    // -- scrub numbers --------------------------------------------------------

    fn set_grade_field_value(grade: &mut vicut_core::ColorGrade, key: &str, value: f32) {
        match key {
            "exposure" => grade.exposure = value,
            "brightness" => grade.brightness = value,
            "contrast" => grade.contrast = value,
            "saturation" => grade.saturation = value,
            "highlights" => grade.highlights = value,
            "shadows" => grade.shadows = value,
            "whites" => grade.whites = value,
            "blacks" => grade.blacks = value,
            "vibrance" => grade.vibrance = value,
            "tint" => grade.tint = value,
            _ => grade.temperature = value,
        }
    }

    fn scrub_set_on_clip(clip: &mut vicut_core::Clip, target: &ScrubTarget, value: f64) -> bool {
        match target {
            ScrubTarget::Transform { field, .. } => {
                let v = value as f32;
                let tr = &mut clip.transform;
                match field {
                    TransformField::X => {
                        let changed = tr.x != Some(v);
                        tr.x = Some(v);
                        changed
                    }
                    TransformField::Y => {
                        let changed = tr.y != Some(v);
                        tr.y = Some(v);
                        changed
                    }
                    TransformField::Scale => {
                        let changed = tr.scale != Some(v);
                        tr.scale = Some(v);
                        tr.scale_x = None;
                        tr.scale_y = None;
                        changed
                    }
                    TransformField::Rotation => {
                        let changed = tr.rotation != Some(v);
                        tr.rotation = Some(v);
                        changed
                    }
                    TransformField::Opacity => {
                        let changed = tr.opacity != Some(v);
                        tr.opacity = Some(v);
                        changed
                    }
                }
            }
            ScrubTarget::Grade { field, .. } => {
                let mut grade = vicut_core::ColorGrade::from_effects(&clip.effects);
                Self::set_grade_field_value(&mut grade, field, value as f32);
                let grade = grade.clamped();
                if vicut_core::ColorGrade::from_effects(&clip.effects) == grade {
                    return false;
                }
                clip.effects.retain(|effect| {
                    !matches!(
                        effect.effect_type,
                        vicut_core::EffectType::Exposure
                            | vicut_core::EffectType::Brightness
                            | vicut_core::EffectType::Contrast
                            | vicut_core::EffectType::Saturate
                            | vicut_core::EffectType::Temperature
                            | vicut_core::EffectType::Highlights
                            | vicut_core::EffectType::Shadows
                            | vicut_core::EffectType::Whites
                            | vicut_core::EffectType::Blacks
                            | vicut_core::EffectType::Vibrance
                    ) && !(effect.effect_type == vicut_core::EffectType::Tint
                        && effect.params.is_none())
                });
                clip.effects.extend(grade.to_effects(&clip.id));
                true
            }
            ScrubTarget::Volume { .. } => {
                let v = (value as f32).clamp(0.0, 2.0);
                let changed = (clip.volume - v).abs() > f32::EPSILON;
                clip.volume = v;
                changed
            }
            ScrubTarget::Speed { .. } => {
                let v = (value as f32).clamp(0.05, 100.0);
                let changed = (clip.speed - v).abs() > f32::EPSILON;
                clip.speed = v;
                changed
            }
            ScrubTarget::TransitionDuration { .. } => false,
        }
    }

    pub(super) fn scrub_value(&self, target: &ScrubTarget) -> Option<f64> {
        match target {
            ScrubTarget::Transform { track, clip, field } => {
                let clip = self.clip_ref(track, clip)?;
                let tr = &clip.transform;
                Some(match field {
                    TransformField::X => f64::from(tr.x.unwrap_or(0.0)),
                    TransformField::Y => f64::from(tr.y.unwrap_or(0.0)),
                    TransformField::Scale => {
                        f64::from(tr.scale.unwrap_or(1.0) * tr.scale_x.unwrap_or(1.0))
                    }
                    TransformField::Rotation => f64::from(tr.rotation.unwrap_or(0.0)),
                    TransformField::Opacity => f64::from(tr.opacity.unwrap_or(1.0)),
                })
            }
            ScrubTarget::Grade { track, clip, field } => {
                let clip = self.clip_ref(track, clip)?;
                let g = vicut_core::ColorGrade::from_effects(&clip.effects);
                Some(match *field {
                    "exposure" => f64::from(g.exposure),
                    "brightness" => f64::from(g.brightness),
                    "contrast" => f64::from(g.contrast),
                    "saturation" => f64::from(g.saturation),
                    "highlights" => f64::from(g.highlights),
                    "shadows" => f64::from(g.shadows),
                    "whites" => f64::from(g.whites),
                    "blacks" => f64::from(g.blacks),
                    "vibrance" => f64::from(g.vibrance),
                    "tint" => f64::from(g.tint),
                    _ => f64::from(g.temperature),
                })
            }
            ScrubTarget::Volume { track, clip } => {
                Some(f64::from(self.clip_ref(track, clip)?.volume))
            }
            ScrubTarget::Speed { track, clip } => {
                Some(f64::from(self.clip_ref(track, clip)?.speed))
            }
            ScrubTarget::TransitionDuration { track, at_ticks } => self
                .project
                .transitions
                .iter()
                .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks)
                .map(|t| t.duration.as_ticks() as f64 / 120_000.0),
        }
    }

    fn scrub_default(target: &ScrubTarget) -> f64 {
        match target {
            ScrubTarget::Transform { field, .. } => match field {
                TransformField::Scale | TransformField::Opacity => 1.0,
                _ => 0.0,
            },
            ScrubTarget::Grade { field, .. } => match *field {
                "brightness" | "contrast" | "saturation" => 1.0,
                _ => 0.0,
            },
            ScrubTarget::Volume { .. } | ScrubTarget::Speed { .. } => 1.0,
            ScrubTarget::TransitionDuration { .. } => 1.0,
        }
    }

    fn scrub_clamp(target: &ScrubTarget, value: f64) -> f64 {
        let (min, max) = match target {
            ScrubTarget::Transform { field, .. } => match field {
                TransformField::X | TransformField::Y => (-4096.0, 4096.0),
                TransformField::Scale => (0.05, 8.0),
                TransformField::Rotation => (-1080.0, 1080.0),
                TransformField::Opacity => (0.0, 1.0),
            },
            ScrubTarget::Grade { field, .. } => match *field {
                "exposure" => (-3.0, 3.0),
                "brightness" | "contrast" | "saturation" => (0.0, 2.0),
                _ => (-1.0, 1.0),
            },
            ScrubTarget::Volume { .. } => (0.0, 2.0),
            ScrubTarget::Speed { .. } => (0.05, 100.0),
            ScrubTarget::TransitionDuration { .. } => (0.05, 30.0),
        };
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            Self::scrub_default(target)
        }
    }

    fn scrub_step(target: &ScrubTarget) -> f64 {
        match target {
            ScrubTarget::Transform { field, .. } => match field {
                TransformField::X | TransformField::Y => 1.0,
                TransformField::Scale => 0.005,
                TransformField::Rotation => 0.5,
                TransformField::Opacity => 0.005,
            },
            ScrubTarget::Grade { field, .. } => {
                if *field == "exposure" {
                    0.01
                } else {
                    0.005
                }
            }
            ScrubTarget::Volume { .. } => 0.005,
            ScrubTarget::Speed { .. } => 0.01,
            ScrubTarget::TransitionDuration { .. } => 0.02,
        }
    }

    fn scrub_apply_live(&mut self, target: &ScrubTarget, value: f64) {
        let value = Self::scrub_clamp(target, value);
        let mut trial = self.project.clone();
        let changed = match target {
            ScrubTarget::TransitionDuration { track, at_ticks } => match trial
                .transitions
                .iter_mut()
                .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks)
            {
                Some(tr) => {
                    let duration = MediaTime::from_ticks((value * 120_000.0).round() as i64);
                    let changed = tr.duration != duration;
                    tr.duration = duration;
                    changed
                }
                None => false,
            },
            ScrubTarget::Transform { track, clip, .. }
            | ScrubTarget::Grade { track, clip, .. }
            | ScrubTarget::Volume { track, clip }
            | ScrubTarget::Speed { track, clip } => match trial
                .tracks
                .find_track_mut(track)
                .and_then(|t| t.clips.iter_mut().find(|c| &c.id == clip))
            {
                Some(c) => Self::scrub_set_on_clip(c, target, value),
                None => false,
            },
        };
        if !changed {
            return;
        }
        if let Err(err) = trial.validate() {
            self.status = Self::validation_message(err);
            return;
        }
        self.project = trial;
        self.bump_rev();
    }

    /// Journaled final apply (typing commit + right-click reset): one
    /// undo checkpoint via the normal mutate paths.
    pub fn apply_scrub_final(&mut self, target: &ScrubTarget, value: f64) -> Result<(), String> {
        let value = Self::scrub_clamp(target, value);
        match target {
            ScrubTarget::TransitionDuration { track, at_ticks } => {
                let saved_future = self.checkpoint();
                let found = self
                    .project
                    .transitions
                    .iter_mut()
                    .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks);
                let Some(tr) = found else {
                    self.rollback(saved_future);
                    return Err("transition not found".to_string());
                };
                let old_duration = tr.duration;
                tr.duration = MediaTime::from_ticks((value * 120_000.0).round() as i64);
                match self.project.validate() {
                    Ok(()) => {
                        self.dirty = true;
                        self.status = "Transition duration updated.".to_string();
                        self.bump_rev();
                        Ok(())
                    }
                    Err(err) => {
                        if let Some(tr) = self
                            .project
                            .transitions
                            .iter_mut()
                            .find(|t| &t.track_id == track && t.at.as_ticks() == *at_ticks)
                        {
                            tr.duration = old_duration;
                        }
                        self.rollback(saved_future);
                        Err(Self::validation_message(err))
                    }
                }
            }
            ScrubTarget::Transform { track, clip, .. }
            | ScrubTarget::Grade { track, clip, .. }
            | ScrubTarget::Volume { track, clip }
            | ScrubTarget::Speed { track, clip } => {
                let track = track.clone();
                let clip = clip.clone();
                let target = target.clone();
                self.mutate_clip(&track, &clip, "Value updated.".to_string(), move |c| {
                    Self::scrub_set_on_clip(c, &target, value)
                })
            }
        }
    }

    /// Wheel-nudge a scrub target by `delta_steps` (one undoable step).
    pub fn nudge_scrub(&mut self, target: &ScrubTarget, delta_steps: f64) {
        let Some(current) = self.scrub_value(target) else {
            return;
        };
        let next = current + delta_steps * Self::scrub_step(target);
        if let Err(message) = self.apply_scrub_final(target, next) {
            self.status = message;
        }
    }

    pub fn begin_scrub(&mut self, target: ScrubTarget, start_x: f32) {
        let track_id = match &target {
            ScrubTarget::Transform { track, .. }
            | ScrubTarget::Grade { track, .. }
            | ScrubTarget::Volume { track, .. }
            | ScrubTarget::Speed { track, .. }
            | ScrubTarget::TransitionDuration { track, .. } => track.as_str(),
        };
        if let Some(track) = self.project.tracks.find_track(track_id)
            && track.locked
        {
            self.status = format!("track '{}' is locked", track.name);
            return;
        }
        let Some(start_value) = self.scrub_value(&target) else {
            self.status = "clip not found for scrub".to_string();
            return;
        };
        self.begin_drag_transaction();
        self.active_drag = Some(ActiveDrag::Scrub {
            target,
            start_x,
            start_value,
        });
    }

    pub fn scrub_reset_default(&mut self, target: &ScrubTarget) {
        let default = Self::scrub_default(target);
        if let Err(message) = self.apply_scrub_final(target, default) {
            self.status = message;
        }
    }

    pub fn open_scrub_typing(
        &mut self,
        target: ScrubTarget,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_text_input(&TextSubmitTarget::Scrub(target), window, cx);
    }

    // -- preview gizmo --------------------------------------------------------

    pub fn begin_gizmo(&mut self, mode: GizmoMode, track: String, clip: String, x: f32, y: f32) {
        if let Some(track_ref) = self.project.tracks.find_track(&track)
            && track_ref.locked
        {
            self.status = format!("track '{}' is locked", track_ref.name);
            return;
        }
        let Some(c) = self.clip_ref(&track, &clip) else {
            return;
        };
        let tr = &c.transform;
        let orig_uniform = tr.scale.unwrap_or(1.0);
        let orig_x = tr.x.unwrap_or(0.0);
        let orig_y = tr.y.unwrap_or(0.0);
        let orig_scale_x = orig_uniform * tr.scale_x.unwrap_or(1.0);
        let orig_scale_y = orig_uniform * tr.scale_y.unwrap_or(1.0);
        let orig_rotation = tr.rotation.unwrap_or(0.0);
        self.timeline.select(&clip);
        self.begin_drag_transaction();
        let center_x = self.monitor_rect.0 + self.monitor_rect.2 / 2.0;
        let center_y = self.monitor_rect.1 + self.monitor_rect.3 / 2.0;
        let start_angle = f64::from(y - center_y).atan2(f64::from(x - center_x));
        self.active_drag = Some(ActiveDrag::Gizmo {
            track,
            clip,
            mode,
            start_x: x,
            start_y: y,
            orig_x,
            orig_y,
            orig_scale_x,
            orig_scale_y,
            orig_uniform,
            orig_rotation,
            start_angle,
        });
    }

    fn gizmo_apply_live(
        &mut self,
        track: &str,
        clip: &str,
        mode: GizmoMode,
        x: f32,
        y: f32,
        shift: bool,
    ) {
        let Some(ActiveDrag::Gizmo {
            start_x,
            start_y,
            orig_x,
            orig_y,
            orig_scale_x,
            orig_scale_y,
            orig_uniform,
            orig_rotation,
            start_angle,
            ..
        }) = &self.active_drag
        else {
            return;
        };
        let (
            start_x,
            start_y,
            orig_x,
            orig_y,
            orig_scale_x,
            orig_scale_y,
            orig_uniform,
            orig_rotation,
            start_angle,
        ) = (
            *start_x,
            *start_y,
            *orig_x,
            *orig_y,
            *orig_scale_x,
            *orig_scale_y,
            *orig_uniform,
            *orig_rotation,
            *start_angle,
        );
        let canvas_w = self.project.width.max(1) as f32;
        let canvas_h = self.project.height.max(1) as f32;
        let scale_x_px = if self.monitor_rect.2 > 0.0 {
            self.monitor_rect.2 / canvas_w
        } else {
            1.0
        };
        let scale_y_px = if self.monitor_rect.3 > 0.0 {
            self.monitor_rect.3 / canvas_h
        } else {
            1.0
        };
        let mut trial = self.project.clone();
        let Some(c) = trial
            .tracks
            .find_track_mut(track)
            .and_then(|t| t.clips.iter_mut().find(|cc| cc.id == clip))
        else {
            return;
        };
        match mode {
            GizmoMode::Move => {
                let mut nx = orig_x + (x - start_x) / scale_x_px.max(0.01);
                let mut ny = orig_y + (y - start_y) / scale_y_px.max(0.01);
                if !shift {
                    if nx.abs() < 12.0 {
                        nx = 0.0;
                    }
                    if ny.abs() < 12.0 {
                        ny = 0.0;
                    }
                }
                c.transform.x = Some(nx);
                c.transform.y = Some(ny);
            }
            GizmoMode::Scale => {
                if shift {
                    let fx = (1.0 + (x - start_x) / self.monitor_rect.2.max(1.0)).clamp(0.05, 8.0);
                    let fy = (1.0 + (y - start_y) / self.monitor_rect.3.max(1.0)).clamp(0.05, 8.0);
                    c.transform.scale_x = Some((orig_scale_x * fx / orig_uniform).clamp(0.05, 8.0));
                    c.transform.scale_y = Some((orig_scale_y * fy / orig_uniform).clamp(0.05, 8.0));
                } else {
                    let f = (1.0 + ((x - start_x) + (y - start_y)) / self.monitor_rect.2.max(1.0))
                        .clamp(0.05, 8.0);
                    c.transform.scale_x = Some((orig_scale_x * f / orig_uniform).clamp(0.05, 8.0));
                    c.transform.scale_y = Some((orig_scale_y * f / orig_uniform).clamp(0.05, 8.0));
                }
            }
            GizmoMode::Rotate => {
                let center_x = self.monitor_rect.0 + self.monitor_rect.2 / 2.0;
                let center_y = self.monitor_rect.1 + self.monitor_rect.3 / 2.0;
                let angle = f64::from(y - center_y).atan2(f64::from(x - center_x));
                let mut rotation = f64::from(orig_rotation) + (angle - start_angle).to_degrees();
                if shift {
                    rotation = (rotation / 15.0).round() * 15.0;
                }
                c.transform.rotation = Some(rotation.clamp(-1080.0, 1080.0) as f32);
            }
        }
        if let Err(err) = trial.validate() {
            self.status = Self::validation_message(err);
            return;
        }
        self.project = trial;
        self.bump_rev();
    }
}
