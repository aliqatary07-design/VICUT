use super::*;

impl EditorState {
    // -- keyframes --------------------------------------------------------------

    fn motion_value_at(&self, clip: &vicut_core::Clip, prop: vicut_core::AnimProp) -> f32 {
        let m = vicut_core::resolve_motion(
            clip.start,
            &clip.keyframes,
            &clip.transform,
            MediaTime::from_ticks(self.timeline.playhead_ticks),
        );
        match prop {
            vicut_core::AnimProp::Opacity => m.opacity,
            vicut_core::AnimProp::Scale => m.scale,
            vicut_core::AnimProp::ScaleX => m.scale_x,
            vicut_core::AnimProp::ScaleY => m.scale_y,
            vicut_core::AnimProp::X => m.x,
            vicut_core::AnimProp::Y => m.y,
            vicut_core::AnimProp::Rotation => m.rotation,
            vicut_core::AnimProp::AnchorX => m.anchor_x,
            vicut_core::AnimProp::AnchorY => m.anchor_y,
        }
    }

    /// Toggle a keyframe for `prop` at the playhead (add with the
    /// currently resolved value, or delete the existing one). One undo.
    pub fn toggle_keyframe_at_playhead(
        &mut self,
        track: &str,
        clip: &str,
        prop: vicut_core::AnimProp,
    ) -> Result<(), String> {
        let (rel, _value, existing_id) = {
            let c = self
                .clip_ref(track, clip)
                .ok_or_else(|| "clip not found".to_string())?;
            let rel = (self.timeline.playhead_ticks - c.start.as_ticks())
                .clamp(0, c.duration.as_ticks().max(0));
            let value = self.motion_value_at(c, prop);
            let existing = c
                .keyframes
                .iter()
                .find(|k| k.prop == prop && k.time.as_ticks() == rel)
                .map(|k| k.id.clone());
            (rel, value, existing)
        };
        if let Some(id) = existing_id {
            return self.mutate_clip(track, clip, "Keyframe deleted.".to_string(), move |c| {
                c.delete_keyframe(&id).is_ok()
            });
        }
        let value = {
            let c = self
                .clip_ref(track, clip)
                .ok_or_else(|| "clip not found".to_string())?;
            self.motion_value_at(c, prop)
        };
        let kf = vicut_core::Keyframe {
            id: self.next_id("kf"),
            prop,
            time: MediaTime::from_ticks(rel),
            value,
            easing: vicut_core::Easing::Linear,
        };
        {
            let c = self
                .clip_ref(track, clip)
                .ok_or_else(|| "clip not found".to_string())?;
            let mut trial = c.clone();
            trial
                .add_keyframe(kf.clone())
                .map_err(Self::validation_message)?;
        }
        self.mutate_clip(track, clip, "Keyframe added.".to_string(), move |c| {
            c.add_keyframe(kf).is_ok()
        })
    }

    pub fn delete_keyframe_by_id(
        &mut self,
        track: &str,
        clip: &str,
        keyframe_id: &str,
    ) -> Result<(), String> {
        let id = keyframe_id.to_string();
        self.mutate_clip(track, clip, "Keyframe deleted.".to_string(), move |c| {
            c.delete_keyframe(&id).is_ok()
        })
    }

    fn next_easing(easing: vicut_core::Easing) -> vicut_core::Easing {
        use vicut_core::Easing;
        let all = [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::Step,
            Easing::EaseInCubic,
            Easing::EaseOutCubic,
            Easing::EaseInOutCubic,
            Easing::Smooth,
            Easing::Bezier {
                x1: 0.42,
                y1: 0.0,
                x2: 0.58,
                y2: 1.0,
            },
        ];
        all.iter()
            .position(|candidate| *candidate == easing)
            .map(|index| all[(index + 1) % all.len()])
            .unwrap_or(Easing::Linear)
    }

    pub fn cycle_keyframe_easing(
        &mut self,
        track: &str,
        clip: &str,
        keyframe_id: &str,
    ) -> Result<(), String> {
        let current = self
            .clip_ref(track, clip)
            .and_then(|c| c.keyframes.iter().find(|k| k.id == keyframe_id))
            .map(|k| k.easing)
            .ok_or_else(|| "keyframe not found".to_string())?;
        let next = Self::next_easing(current);
        let id = keyframe_id.to_string();
        self.mutate_clip(
            track,
            clip,
            "Keyframe easing updated.".to_string(),
            move |c| c.set_keyframe_easing(&id, next).is_ok(),
        )
    }

    /// Set a clip's color grade (Exposure/Brightness/Contrast/Saturation/
    /// Temperature) as its effect stack. Non-grade effects are preserved;
    /// identity fields drop out of the stack entirely.
    pub fn set_clip_grade(
        &mut self,
        track_id: &str,
        clip_id: &str,
        grade: vicut_core::ColorGrade,
    ) -> Result<(), String> {
        if !grade.is_valid() {
            return Err(
                "grade values out of range (exposure ±3, brightness/contrast/saturation \
                 0..2, temperature ±1)"
                    .to_string(),
            );
        }
        let grade = grade.clamped();
        self.mutate_clip(
            track_id,
            clip_id,
            "Color grade updated.".to_string(),
            move |clip| {
                let changed = vicut_core::ColorGrade::from_effects(&clip.effects) != grade;
                clip.effects.retain(|effect| {
                    // Grade effects are replaced wholesale below. A param-less
                    // Tint is the grade tint (-1..1); a Tint carrying color
                    // params is a wash effect and survives.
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
                clip.effects.extend(grade.to_effects(clip_id));
                changed
            },
        )
    }

    /// Set (or clear, with `None`) a clip's inline 3D LUT. Replaces any
    /// existing Lut effect; other effects are preserved. One undo step.
    pub fn set_clip_lut(
        &mut self,
        track_id: &str,
        clip_id: &str,
        lut: Option<vicut_core::LutData>,
    ) -> Result<(), String> {
        if let Some(data) = &lut {
            let engine_lut = vicut_engine_api::Lut3d {
                size: data.size,
                data: data.table.clone(),
            };
            engine_lut.validate().map_err(|err| err.to_string())?;
            if data.size == 0 || data.table.len() != (data.size as usize).pow(3) * 3 {
                return Err("LUT table length does not match its size".to_string());
            }
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "3D LUT updated.".to_string(),
            move |clip| {
                let had_lut = clip
                    .effects
                    .iter()
                    .any(|effect| effect.effect_type == vicut_core::EffectType::Lut);
                clip.effects
                    .retain(|effect| effect.effect_type != vicut_core::EffectType::Lut);
                if let Some(data) = lut {
                    clip.effects.push(vicut_core::Effect {
                        id: format!("{clip_id}-lut"),
                        effect_type: vicut_core::EffectType::Lut,
                        amount: 1.0,
                        opacity: None,
                        mask: None,
                        params: Some(vicut_core::EffectParams {
                            lut: Some(data),
                            ..Default::default()
                        }),
                    });
                    true
                } else {
                    had_lut
                }
            },
        )
    }

    /// Attach (or detach) a mask on the clip's effects. The GPU preview
    /// applies the mask from the first masked effect; with no effects a
    /// mask needs a host, so an identity Exposure carries it.
    pub fn set_clip_mask(
        &mut self,
        track_id: &str,
        clip_id: &str,
        mask: Option<vicut_core::EffectMask>,
    ) -> Result<(), String> {
        if let Some(m) = &mask {
            if !m.feather.is_finite()
                || !(0.0..=1.0).contains(&m.feather)
                || !m.rotation.is_finite()
            {
                return Err("mask feather must be within 0..=1 and rotation finite".to_string());
            }
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "Mask updated.".to_string(),
            move |clip| {
                if let Some(mask) = mask {
                    if clip.effects.is_empty() {
                        clip.effects.push(vicut_core::Effect {
                            id: format!("{clip_id}-mask-host"),
                            effect_type: vicut_core::EffectType::Exposure,
                            amount: 0.0,
                            opacity: None,
                            mask: Some(mask),
                            params: None,
                        });
                    } else {
                        for effect in &mut clip.effects {
                            effect.mask = Some(mask.clone());
                        }
                    }
                    true
                } else {
                    let had = clip.effects.iter().any(|effect| effect.mask.is_some());
                    for effect in &mut clip.effects {
                        effect.mask = None;
                    }
                    had
                }
            },
        )
    }

    /// Set (or clear) the clip's chroma-key effect: similarity is the
    /// full-transparency distance, smoothness the soft edge, and the key
    /// color an optional `#RRGGBB` hex (green screen when unset).
    pub fn set_clip_chroma(
        &mut self,
        track_id: &str,
        clip_id: &str,
        chroma: Option<(f32, f32, Option<String>)>,
    ) -> Result<(), String> {
        if let Some((similarity, smoothness, _)) = &chroma {
            if !similarity.is_finite()
                || !(0.0..=1.0).contains(similarity)
                || !smoothness.is_finite()
                || !(0.0..=1.0).contains(smoothness)
            {
                return Err("chroma similarity and smoothness must be within 0..=1".to_string());
            }
        }
        self.mutate_clip(
            track_id,
            clip_id,
            "Chroma key updated.".to_string(),
            move |clip| {
                let had = clip
                    .effects
                    .iter()
                    .any(|effect| effect.effect_type == vicut_core::EffectType::Chroma);
                clip.effects
                    .retain(|effect| effect.effect_type != vicut_core::EffectType::Chroma);
                if let Some((similarity, smoothness, key_hex)) = chroma {
                    clip.effects.push(vicut_core::Effect {
                        id: format!("{clip_id}-chroma"),
                        effect_type: vicut_core::EffectType::Chroma,
                        amount: similarity,
                        opacity: None,
                        mask: None,
                        params: Some(vicut_core::EffectParams {
                            color: key_hex,
                            smooth: Some(smoothness),
                            ..Default::default()
                        }),
                    });
                    true
                } else {
                    had
                }
            },
        )
    }

    /// Grade the first selected clip (Browser Effects presets).
    pub fn set_selected_grade(&mut self, grade: vicut_core::ColorGrade) -> Result<(), String> {
        let Some(clip_id) = self.timeline.selection.first().cloned() else {
            return Err("select a clip to grade it".to_string());
        };
        let (track_id, _, _) = self
            .clip_location(&clip_id)
            .ok_or_else(|| "selected clip no longer exists".to_string())?;
        self.set_clip_grade(&track_id, &clip_id, grade)
    }
}
