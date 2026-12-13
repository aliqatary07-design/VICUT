//! Render plan utilities for plugins

use crate::api::RenderPlanView;
use serde_json::Value;
use std::collections::HashMap;
use vicut_core::{Background, CaptionCue, ClipTransition, FrameRate, MediaTime, TrackKind};

/// Convert RenderPlanView to vicut_core RenderPlan for EDL generation
impl From<RenderPlanView> for vicut_core::RenderPlan {
    fn from(view: RenderPlanView) -> Self {
        use vicut_core::render_plan::{
            RenderAdjustment, RenderMulticam, RenderPlan, RenderSegment, RenderTrackState,
        };

        let tracks = view
            .tracks
            .into_iter()
            .map(|t| RenderTrackState {
                id: t.id,
                kind: t.kind,
                name: t.name,
                order: t.order,
                muted: t.muted,
                locked: t.locked,
                visible: t.visible,
                solo: t.solo,
            })
            .collect();

        let segments = view
            .segments
            .into_iter()
            .map(|s| {
                let mut effects = Vec::new();
                for e in s.effects {
                    effects.push(vicut_core::Effect {
                        id: e.id,
                        effect_type: match e.kind.as_str() {
                            "blur" => vicut_core::EffectType::Blur,
                            "brightness" => vicut_core::EffectType::Brightness,
                            "contrast" => vicut_core::EffectType::Contrast,
                            "grayscale" => vicut_core::EffectType::Grayscale,
                            "saturate" => vicut_core::EffectType::Saturate,
                            "sharpen" => vicut_core::EffectType::Sharpen,
                            "exposure" => vicut_core::EffectType::Exposure,
                            "temperature" => vicut_core::EffectType::Temperature,
                            "tint" => vicut_core::EffectType::Tint,
                            "vignette" => vicut_core::EffectType::Vignette,
                            "grain" => vicut_core::EffectType::Grain,
                            "chroma" => vicut_core::EffectType::Chroma,
                            "hsl" => vicut_core::EffectType::Hsl,
                            "curves" => vicut_core::EffectType::Curves,
                            "wheels" => vicut_core::EffectType::Wheels,
                            "lut" => vicut_core::EffectType::Lut,
                            _ => vicut_core::EffectType::Blur,
                        },
                        amount: e.amount,
                        opacity: None,
                        mask: None,
                        params: None,
                    });
                }

                let mut keyframes_map = HashMap::new();
                for (prop, kfs) in s.keyframes {
                    keyframes_map.insert(
                        prop,
                        kfs.into_iter()
                            .map(|kf| vicut_core::motion::Keyframe {
                                id: kf.id.unwrap_or_default(),
                                prop: match kf.prop.as_str() {
                                    "opacity" => vicut_core::motion::AnimProp::Opacity,
                                    "scale" => vicut_core::motion::AnimProp::Scale,
                                    "scaleX" => vicut_core::motion::AnimProp::ScaleX,
                                    "scaleY" => vicut_core::motion::AnimProp::ScaleY,
                                    "x" => vicut_core::motion::AnimProp::X,
                                    "y" => vicut_core::motion::AnimProp::Y,
                                    "rotation" => vicut_core::motion::AnimProp::Rotation,
                                    "anchorX" => vicut_core::motion::AnimProp::AnchorX,
                                    "anchorY" => vicut_core::motion::AnimProp::AnchorY,
                                    _ => vicut_core::motion::AnimProp::Opacity,
                                },
                                time: MediaTime::from_ticks(kf.time_ticks),
                                value: kf.value,
                                easing: parse_easing(&kf.easing),
                            })
                            .collect(),
                    );
                }

                RenderSegment {
                    clip_id: s.clip_id,
                    clip_name: s.clip_name,
                    track_id: s.track_id,
                    track_kind: s.track_kind,
                    track_order: s.track_order,
                    start_ticks: s.start_ticks,
                    end_ticks: s.end_ticks,
                    duration_ticks: s.duration_ticks,
                    source_in_ticks: s.source_in_ticks,
                    source_out_ticks: s.source_out_ticks,
                    speed: s.speed,
                    volume: s.volume,
                    fade_in_ticks: 0,
                    fade_out_ticks: 0,
                    asset_id: s.asset_id,
                    compound_id: None,
                    compound_name: None,
                    multicam: None,
                    keyframes: Value::Object(
                        keyframes_map
                            .into_iter()
                            .map(|(k, v)| {
                                (
                                    k,
                                    Value::Array(v.into_iter().map(serde_json::to_value).collect()),
                                )
                            })
                            .collect(),
                    ),
                    effects: effects
                        .into_iter()
                        .map(|e| serde_json::to_value(e).unwrap_or(Value::Null))
                        .collect(),
                    transform: None,
                    time_map: None,
                    text: None,
                }
            })
            .collect();

        let captions = view
            .captions
            .into_iter()
            .map(|c| CaptionCue {
                id: c.id,
                start: MediaTime::from_ticks(c.start),
                end: MediaTime::from_ticks(c.end),
                text: c.text,
            })
            .collect();

        let transitions = view
            .transitions
            .into_iter()
            .map(|t| ClipTransition {
                id: t.id,
                track_id: t.track_id,
                at: MediaTime::from_ticks(t.at),
                duration: MediaTime::from_ticks(t.duration),
                kind: match t.kind.as_str() {
                    "crossDissolve" => vicut_core::TransitionType::CrossDissolve,
                    "wipe" => vicut_core::TransitionType::Wipe,
                    "slide" => vicut_core::TransitionType::Slide,
                    "zoom" => vicut_core::TransitionType::Zoom,
                    "blur" => vicut_core::TransitionType::Blur,
                    _ => vicut_core::TransitionType::CrossDissolve,
                },
                direction: t.direction.map(|d| match d.as_str() {
                    "forward" => vicut_core::TransitionDirection::Forward,
                    "reverse" => vicut_core::TransitionDirection::Reverse,
                    _ => vicut_core::TransitionDirection::Forward,
                }),
            })
            .collect();

        RenderPlan {
            version: view.version,
            project_id: view.project_id,
            project_name: view.project_name,
            width: view.width,
            height: view.height,
            fps: view.fps,
            duration_ticks: view.duration_ticks,
            background: None,
            tracks,
            segments,
            captions,
            caption_style: None,
            transitions,
            adjustments: vec![],
        }
    }
}

fn parse_easing(s: &str) -> vicut_core::motion::Easing {
    match s {
        "linear" => vicut_core::motion::Easing::Linear,
        "easeIn" => vicut_core::motion::Easing::EaseIn,
        "easeOut" => vicut_core::motion::Easing::EaseOut,
        "easeInOut" => vicut_core::motion::Easing::EaseInOut,
        "step" => vicut_core::motion::Easing::Step,
        "easeInCubic" => vicut_core::motion::Easing::EaseInCubic,
        "easeOutCubic" => vicut_core::motion::Easing::EaseOutCubic,
        "easeInOutCubic" => vicut_core::motion::Easing::EaseInOutCubic,
        "smooth" => vicut_core::motion::Easing::Smooth,
        _ => vicut_core::motion::Easing::Linear,
    }
}

/// Generate EDL from RenderPlanView
pub fn render_plan_to_edl(view: &RenderPlanView) -> String {
    let core_plan: vicut_core::RenderPlan = view.clone().into();
    vicut_core::render_plan::render_plan_to_edl(&core_plan)
}
