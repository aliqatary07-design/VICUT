//! Headless render plan — same schema as desktop/web for deterministic rendering.
//!
//! This module mirrors `apps/desktop/src/render_plan.rs` exactly,
//! ensuring the same RenderPlan/document contracts across all targets.

use serde_json::Value;
use vicut_core::{Background, CaptionCue, Clip, ClipTransition, FrameRate, Project, TrackKind};

/// Render-plan schema version. Matches the web/desktop `RenderPlan.version`.
pub const RENDER_PLAN_VERSION: u32 = 4;

/// Ticks per second — must match `vicut_core::time::TICKS_PER_SECOND`.
pub const TICKS_PER_SECOND: i64 = 120_000;

#[must_use]
pub fn ticks_to_seconds(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_SECOND as f64
}

/// Per-lane snapshot in paint order (video bottom → top, then audio).
#[derive(Clone, Debug)]
pub struct RenderTrackState {
    pub id: String,
    pub kind: TrackKind,
    pub name: String,
    pub order: usize,
    pub muted: bool,
    pub locked: bool,
    pub visible: bool,
    pub solo: bool,
}

/// One clip occurrence on the timeline — the unit the renderer schedules.
#[derive(Clone, Debug)]
pub struct RenderSegment {
    pub clip_id: String,
    pub clip_name: String,
    pub track_id: String,
    pub track_kind: TrackKind,
    pub track_order: usize,
    pub start_ticks: i64,
    pub end_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    pub source_out_ticks: i64,
    pub speed: f32,
    pub volume: f32,
    pub fade_in_ticks: i64,
    pub fade_out_ticks: i64,
    pub asset_id: Option<String>,
    pub compound_id: Option<String>,
    pub compound_name: Option<String>,
    pub multicam: Option<RenderMulticam>,
    /// Animation input, grouped by prop (sorted copies of the clip keys).
    pub keyframes: Value,
    /// Filter stack in application order.
    pub effects: Vec<Value>,
    pub transform: Option<Value>,
    pub time_map: Option<Value>,
    pub text: Option<Value>,
}

/// Multicam provenance carried on a resolved segment.
#[derive(Clone, Debug)]
pub struct RenderMulticam {
    pub active_angle_id: String,
    pub angle_name: String,
    pub angle_count: usize,
}

/// One adjustment-layer occurrence (grade, not picture).
#[derive(Clone, Debug)]
pub struct RenderAdjustment {
    pub clip_id: String,
    pub track_id: String,
    pub track_order: usize,
    pub start_ticks: i64,
    pub end_ticks: i64,
    pub effects: Vec<Value>,
    pub strength: f32,
}

/// The deterministic snapshot a renderer consumes.
#[derive(Clone, Debug)]
pub struct RenderPlan {
    pub version: u32,
    pub project_id: String,
    pub project_name: String,
    pub width: u32,
    pub height: u32,
    pub fps: FrameRate,
    pub duration_ticks: i64,
    pub background: Option<Background>,
    pub tracks: Vec<RenderTrackState>,
    pub segments: Vec<RenderSegment>,
    pub captions: Vec<CaptionCue>,
    pub caption_style: Option<Value>,
    pub transitions: Vec<ClipTransition>,
    pub adjustments: Vec<RenderAdjustment>,
}

/// Deterministic paint order: main (0), overlays in array order, then audio.
#[must_use]
pub fn render_track_order(project: &Project) -> std::collections::HashMap<String, usize> {
    let mut order = std::collections::HashMap::new();
    order.insert(project.tracks.main.id.clone(), 0);
    let mut next = 1;
    for track in &project.tracks.overlay {
        if !order.contains_key(&track.id) {
            order.insert(track.id.clone(), next);
            next += 1;
        }
    }
    for track in &project.tracks.audio {
        if !order.contains_key(&track.id) {
            order.insert(track.id.clone(), next);
            next += 1;
        }
    }
    order
}

fn track_kind_to_str(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Overlay => "overlay",
        TrackKind::Main => "main",
        TrackKind::Audio => "audio",
    }
}

/// Snapshot everything a renderer needs (pure; never touches UI state).
#[must_use]
pub fn build_render_plan(project: &Project) -> RenderPlan {
    let order = render_track_order(project);

    let mut tracks: Vec<RenderTrackState> = Vec::new();
    let mut push_track = |track: &vicut_core::Track| {
        tracks.push(RenderTrackState {
            id: track.id.clone(),
            kind: track.kind,
            name: track.name.clone(),
            order: order.get(&track.id).copied().unwrap_or(usize::MAX),
            muted: track.muted,
            locked: track.locked,
            visible: track.visible,
            solo: track.solo,
        });
    };
    push_track(&project.tracks.main);
    for track in &project.tracks.overlay {
        push_track(track);
    }
    for track in &project.tracks.audio {
        push_track(track);
    }
    tracks.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));

    let mut segments = Vec::new();
    let mut adjustments = Vec::new();
    let mut all_lanes: Vec<&vicut_core::Track> = vec![&project.tracks.main];
    all_lanes.extend(project.tracks.overlay.iter());
    all_lanes.extend(project.tracks.audio.iter());

    for track in all_lanes {
        let track_order = order.get(&track.id).copied().unwrap_or(usize::MAX);
        for clip in &track.clips {
            if let Some(adjustment) = &clip.adjustment {
                adjustments.push(RenderAdjustment {
                    clip_id: clip.id.clone(),
                    track_id: track.id.clone(),
                    track_order,
                    start_ticks: clip.start.as_ticks(),
                    end_ticks: clip.end().as_ticks(),
                    effects: vicut_core::adjustment_effective_effects(adjustment)
                        .iter()
                        .map(effect_to_json)
                        .collect(),
                    strength: adjustment.strength.unwrap_or(1.0),
                });
                continue;
            }
            if let Some(compound) = &clip.compound {
                for expanded in
                    vicut_core::expand_compound(clip.start, clip.duration, &compound.clips)
                {
                    let pseudo = Clip {
                        id: expanded.id.clone(),
                        track_id: track.id.clone(),
                        name: expanded.name.clone(),
                        start: expanded.start,
                        duration: expanded.duration,
                        source_in: expanded.source_in,
                        speed: expanded.speed,
                        volume: expanded.volume,
                        fade_in: vicut_core::MediaTime::ZERO,
                        fade_out: vicut_core::MediaTime::ZERO,
                        asset_id: expanded.asset_id.clone(),
                        keyframes: Vec::new(),
                        effects: Vec::new(),
                        transform: vicut_core::ClipTransform::default(),
                        time_map: vicut_core::ClipTimeMap::default(),
                        text: None,
                        compound: None,
                        adjustment: None,
                        tracking: None,
                        multicam: None,
                        link_group_id: None,
                        color_label: None,
                    };
                    segments.push(segment_for(
                        &pseudo,
                        &track.id,
                        track.kind,
                        track_order,
                        Some((clip.id.clone(), clip.name.clone())),
                    ));
                }
                continue;
            }
            segments.push(segment_for(clip, &track.id, track.kind, track_order, None));
        }
    }
    segments.sort_by(|a, b| {
        a.start_ticks
            .cmp(&b.start_ticks)
            .then_with(|| a.track_order.cmp(&b.track_order))
            .then_with(|| a.clip_id.cmp(&b.clip_id))
    });

    let mut captions = project.captions.clone();
    captions.sort_by(|a, b| {
        a.start
            .as_ticks()
            .cmp(&b.start.as_ticks())
            .then_with(|| a.end.as_ticks().cmp(&b.end.as_ticks()))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut transitions = project.transitions.clone();
    transitions.sort_by(|a, b| {
        a.track_id
            .cmp(&b.track_id)
            .then_with(|| a.at.as_ticks().cmp(&b.at.as_ticks()))
            .then_with(|| a.id.cmp(&b.id))
    });

    adjustments.sort_by(|a, b| {
        a.track_order
            .cmp(&b.track_order)
            .then_with(|| a.clip_id.cmp(&b.clip_id))
    });

    RenderPlan {
        version: RENDER_PLAN_VERSION,
        project_id: project.id.clone(),
        project_name: project.name.clone(),
        width: project.width,
        height: project.height,
        fps: project.fps,
        duration_ticks: project_duration_ticks(project),
        background: project.background.clone(),
        tracks,
        segments,
        captions,
        caption_style: project.caption_style.as_ref().map(caption_style_to_json),
        transitions,
        adjustments,
    }
}

fn segment_for(
    clip: &Clip,
    track_id: &str,
    track_kind: TrackKind,
    track_order: usize,
    compound: Option<(String, String)>,
) -> RenderSegment {
    let (asset_id, source_in) = match clip
        .multicam
        .as_ref()
        .and_then(vicut_core::resolve_multicam_source)
    {
        Some(angle) => (angle.asset_id.clone(), angle.source_in.as_ticks()),
        None => (clip.asset_id.clone(), clip.source_in.as_ticks()),
    };
    let multicam = clip.multicam.as_ref().and_then(|mc| {
        vicut_core::resolve_multicam_source(mc).map(|angle| RenderMulticam {
            active_angle_id: angle.id.clone(),
            angle_name: angle.name.clone(),
            angle_count: mc.angles.len(),
        })
    });
    let duration = clip.duration.as_ticks();
    RenderSegment {
        clip_id: clip.id.clone(),
        clip_name: clip.name.clone(),
        track_id: track_id.to_string(),
        track_kind,
        track_order,
        start_ticks: clip.start.as_ticks(),
        end_ticks: clip.start.as_ticks() + duration,
        duration_ticks: duration,
        source_in_ticks: source_in,
        source_out_ticks: (source_in as f64 + duration as f64 * clip.speed as f64).round() as i64,
        speed: clip.speed,
        volume: clip.volume,
        fade_in_ticks: clip.fade_in.as_ticks(),
        fade_out_ticks: clip.fade_out.as_ticks(),
        asset_id,
        compound_id: compound.as_ref().map(|(id, _)| id.clone()),
        compound_name: compound.as_ref().map(|(_, name)| name.clone()),
        multicam,
        keyframes: Value::Object(keyframes_to_json(&clip.keyframes)),
        effects: clip.effects.iter().map(effect_to_json).collect(),
        transform: transform_to_json(&clip.transform),
        time_map: time_map_to_json(&clip.time_map),
        text: clip.text.as_ref().map(text_style_to_json),
    }
}

/// Serialize a plan to canonical JSON (object keys sorted; arrays in the
/// deterministic plan order). `serde_json::Map` is BTree-backed, so plain
/// `to_string` is already canonical for objects.
#[must_use]
pub fn render_plan_to_json(plan: &RenderPlan) -> String {
    serde_json::to_string_pretty(&render_plan_to_value(plan)).unwrap_or_else(|_| "{}".to_string())
}

fn render_plan_to_value(plan: &RenderPlan) -> Value {
    serde_json::json!({
        "version": plan.version,
        "projectId": plan.project_id,
        "projectName": plan.project_name,
        "width": plan.width,
        "height": plan.height,
        "fps": { "numerator": plan.fps.numerator, "denominator": plan.fps.denominator },
        "durationTicks": plan.duration_ticks,
        "background": plan.background.as_ref().map(|b| match b {
            Background::Color(color) => serde_json::json!({ "kind": "color", "color": color }),
            Background::Gradient { from, to, angle } =>
                serde_json::json!({ "kind": "gradient", "from": from, "to": to, "angle": angle }),
        }),
        "tracks": plan.tracks.iter().map(|t| serde_json::json!({
            "id": t.id, "kind": track_kind_to_str(t.kind), "name": t.name, "order": t.order,
            "muted": t.muted, "locked": t.locked, "visible": t.visible, "solo": t.solo,
        })).collect::<Vec<_>>(),
        "segments": plan.segments.iter().map(|s| {
            let mut seg = serde_json::Map::new();
            seg.insert("clipId".to_string(), Value::String(s.clip_id.clone()));
            seg.insert("clipName".to_string(), Value::String(s.clip_name.clone()));
            seg.insert("trackId".to_string(), Value::String(s.track_id.clone()));
            seg.insert("trackKind".to_string(), Value::String(track_kind_to_str(s.track_kind).to_string()));
            seg.insert("trackOrder".to_string(), Value::from(s.track_order as u64));
            seg.insert("startTicks".to_string(), Value::from(s.start_ticks));
            seg.insert("endTicks".to_string(), Value::from(s.end_ticks));
            seg.insert("durationTicks".to_string(), Value::from(s.duration_ticks));
            seg.insert("sourceInTicks".to_string(), Value::from(s.source_in_ticks));
            seg.insert("sourceOutTicks".to_string(), Value::from(s.source_out_ticks));
            seg.insert("speed".to_string(), serde_json::json!(s.speed));
            seg.insert("volume".to_string(), serde_json::json!(s.volume));
            seg.insert("fadeInTicks".to_string(), Value::from(s.fade_in_ticks));
            seg.insert("fadeOutTicks".to_string(), Value::from(s.fade_out_ticks));
            if let Some(asset_id) = &s.asset_id {
                seg.insert("assetId".to_string(), Value::String(asset_id.clone()));
            }
            if let Some(compound_id) = &s.compound_id {
                seg.insert("compoundId".to_string(), Value::String(compound_id.clone()));
            }
            if let Some(compound_name) = &s.compound_name {
                seg.insert("compoundName".to_string(), Value::String(compound_name.clone()));
            }
            if let Some(mc) = &s.multicam {
                seg.insert("multicam".to_string(), serde_json::json!({
                    "activeAngleId": mc.active_angle_id,
                    "angleName": mc.angle_name,
                    "angleCount": mc.angle_count,
                }));
            }
            seg.insert("keyframes".to_string(), s.keyframes.clone());
            seg.insert("effects".to_string(), Value::Array(s.effects.clone()));
            if let Some(transform) = &s.transform {
                seg.insert("transform".to_string(), transform.clone());
            }
            if let Some(time_map) = &s.time_map {
                seg.insert("timeMap".to_string(), time_map.clone());
            }
            if let Some(text) = &s.text {
                seg.insert("text".to_string(), text.clone());
            }
            Value::Object(seg)
        }).collect::<Vec<_>>(),
        "captions": plan.captions.iter().map(|c| serde_json::json!({
            "id": c.id, "start": c.start.as_ticks(), "end": c.end.as_ticks(), "text": c.text,
        })).collect::<Vec<_>>(),
        "captionStyle": plan.caption_style.clone().unwrap_or(Value::Null),
        "transitions": plan.transitions.iter().map(|t| serde_json::json!({
            "id": t.id, "trackId": t.track_id, "at": t.at.as_ticks(),
            "durationTicks": t.duration.as_ticks(),
        })).collect::<Vec<_>>(),
        "adjustments": plan.adjustments.iter().map(|a| serde_json::json!({
            "clipId": a.clip_id, "trackId": a.track_id, "trackOrder": a.track_order,
            "startTicks": a.start_ticks, "endTicks": a.end_ticks,
            "effects": a.effects, "strength": a.strength,
        })).collect::<Vec<_>>(),
    })
}

/// FNV-1a hash (hex) of the canonical plan JSON — cheap change detection.
/// Same `fnv1a_........` shape as the web `hashRenderPlan`.
#[must_use]
pub fn hash_render_plan(plan: &RenderPlan) -> String {
    let canonical: Value = serde_json::from_str(
        &serde_json::to_string(&render_plan_to_value(plan)).unwrap_or_default(),
    )
    .unwrap_or(Value::Null);
    let json = serde_json::to_string(&canonical).unwrap_or_default();
    let mut hash: u32 = 0x811c_9dc5;
    for byte in json.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("fnv1a_{hash:08x}")
}

/// Human-readable edit decision list, useful for debugging + handoff.
/// Same `# VICUT EDL v4` header shape as the web/desktop printer.
#[must_use]
pub fn render_plan_to_edl(plan: &RenderPlan) -> String {
    let mut lines = vec![
        format!(
            "# VICUT EDL v{} — {} ({})",
            plan.version, plan.project_name, plan.project_id
        ),
        format!(
            "# canvas {}x{} @ {}/{}fps",
            plan.width, plan.height, plan.fps.numerator, plan.fps.denominator
        ),
        format!("# duration {:.3}s", ticks_to_seconds(plan.duration_ticks)),
        match &plan.background {
            Some(Background::Color(c)) => format!("# background color {c}"),
            Some(Background::Gradient { from, to, angle }) => {
                format!("# background gradient {from}->{to} @{angle}")
            }
            None => "# background default".to_string(),
        },
        String::new(),
    ];
    for track in &plan.tracks {
        let mut flags = vec![if track.muted { "muted" } else { "audible" }.to_string()];
        if track.kind == TrackKind::Audio {
            flags.push(if track.locked { "locked" } else { "unlocked" }.to_string());
        } else {
            flags.push(if track.visible { "visible" } else { "hidden" }.to_string());
        }
        if track.solo {
            flags.push("solo".to_string());
        }
        if track.locked && track.kind != TrackKind::Audio {
            flags.push("locked".to_string());
        }
        lines.push(format!(
            "## lane {} [{}] {} ({})",
            track.order,
            track_kind_to_str(track.kind),
            track.name,
            flags.join(",")
        ));
    }
    lines.push(String::new());
    for (index, segment) in plan.segments.iter().enumerate() {
        let key_count = segment.keyframes.as_object().map_or(0, |map| {
            map.values()
                .filter_map(Value::as_array)
                .map(Vec::len)
                .sum::<usize>()
        });
        let mut parts = vec![format!(
            "{:03} [{}#{}] {} timeline {:.3}→{:.3}s src+{:.3}s→+{:.3}s {}x vol {}",
            index + 1,
            track_kind_to_str(segment.track_kind),
            segment.track_order,
            segment.clip_name,
            ticks_to_seconds(segment.start_ticks),
            ticks_to_seconds(segment.end_ticks),
            ticks_to_seconds(segment.source_in_ticks),
            ticks_to_seconds(segment.source_out_ticks),
            segment.speed,
            segment.volume,
        )];
        if segment.fade_in_ticks > 0 || segment.fade_out_ticks > 0 {
            parts.push(format!(
                " fades {}/{}t",
                segment.fade_in_ticks, segment.fade_out_ticks
            ));
        }
        match &segment.asset_id {
            Some(asset_id) => parts.push(format!(" asset {asset_id}")),
            None => parts.push(" (no asset)".to_string()),
        }
        if let Some(compound_id) = &segment.compound_id {
            parts.push(format!(
                " nest {}::{compound_id}",
                segment.compound_name.as_deref().unwrap_or(compound_id)
            ));
        }
        if let Some(mc) = &segment.multicam {
            parts.push(format!(
                " cam {}[{}] 1/{}",
                mc.angle_name, mc.active_angle_id, mc.angle_count
            ));
        }
        if key_count > 0 {
            parts.push(format!(" {key_count} keys"));
        }
        if !segment.effects.is_empty() {
            parts.push(format!(" {} fx", segment.effects.len()));
        }
        lines.push(parts.concat());
    }
    if !plan.captions.is_empty() {
        lines.push(String::new());
        lines.push("# captions".to_string());
        for cue in &plan.captions {
            lines.push(format!(
                "  {} {:.3}→{:.3}s {}",
                cue.id,
                ticks_to_seconds(cue.start.as_ticks()),
                ticks_to_seconds(cue.end.as_ticks()),
                cue.text
            ));
        }
    }
    if !plan.adjustments.is_empty() {
        lines.push(String::new());
        lines.push("# adjustments".to_string());
        for adjustment in &plan.adjustments {
            lines.push(format!(
                "  {} lane {} {:.3}→{:.3}s {} fx strength {}",
                adjustment.clip_id,
                adjustment.track_order,
                ticks_to_seconds(adjustment.start_ticks),
                ticks_to_seconds(adjustment.end_ticks),
                adjustment.effects.len(),
                adjustment.strength,
            ));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

fn project_duration_ticks(project: &Project) -> i64 {
    let mut max = project.tracks.main.duration().as_ticks();
    for t in project
        .tracks
        .overlay
        .iter()
        .chain(project.tracks.audio.iter())
    {
        max = max.max(t.duration().as_ticks());
    }
    max
}

// --- JSON serializers (mirror desktop project_file.rs) ---

fn keyframes_to_json(keyframes: &[vicut_core::motion::Keyframe]) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    for kf in keyframes {
        let prop_str = match kf.prop {
            vicut_core::motion::AnimProp::Opacity => "opacity",
            vicut_core::motion::AnimProp::Scale => "scale",
            vicut_core::motion::AnimProp::ScaleX => "scaleX",
            vicut_core::motion::AnimProp::ScaleY => "scaleY",
            vicut_core::motion::AnimProp::X => "x",
            vicut_core::motion::AnimProp::Y => "y",
            vicut_core::motion::AnimProp::Rotation => "rotation",
            vicut_core::motion::AnimProp::AnchorX => "anchorX",
            vicut_core::motion::AnimProp::AnchorY => "anchorY",
        };
        let entry = map
            .entry(prop_str.to_string())
            .or_insert_with(|| serde_json::json!([]));
        if let Some(arr) = entry.as_array_mut() {
            let easing_str = match &kf.easing {
                vicut_core::motion::Easing::Linear => "linear",
                vicut_core::motion::Easing::EaseIn => "easeIn",
                vicut_core::motion::Easing::EaseOut => "easeOut",
                vicut_core::motion::Easing::EaseInOut => "easeInOut",
                vicut_core::motion::Easing::Step => "step",
                vicut_core::motion::Easing::EaseInCubic => "easeInCubic",
                vicut_core::motion::Easing::EaseOutCubic => "easeOutCubic",
                vicut_core::motion::Easing::EaseInOutCubic => "easeInOutCubic",
                vicut_core::motion::Easing::Smooth => "smooth",
                vicut_core::motion::Easing::Bezier { x1, y1, x2, y2 } => {
                    let obj = serde_json::json!({
                        "id": kf.id,
                        "time": kf.time.as_ticks(),
                        "value": kf.value,
                        "easing": "bezier",
                        "handles": { "x1": x1, "y1": y1, "x2": x2, "y2": y2 },
                    });
                    arr.push(obj);
                    continue;
                }
            };
            arr.push(serde_json::json!({
                "id": kf.id,
                "time": kf.time.as_ticks(),
                "value": kf.value,
                "easing": easing_str,
            }));
        }
    }
    map
}

fn effect_to_json(effect: &vicut_core::Effect) -> Value {
    let type_str = match effect.effect_type {
        vicut_core::EffectType::Blur => "blur",
        vicut_core::EffectType::Brightness => "brightness",
        vicut_core::EffectType::Contrast => "contrast",
        vicut_core::EffectType::Grayscale => "grayscale",
        vicut_core::EffectType::Saturate => "saturate",
        vicut_core::EffectType::Sharpen => "sharpen",
        vicut_core::EffectType::Exposure => "exposure",
        vicut_core::EffectType::Temperature => "temperature",
        vicut_core::EffectType::Tint => "tint",
        vicut_core::EffectType::Vignette => "vignette",
        vicut_core::EffectType::Grain => "grain",
        vicut_core::EffectType::Chroma => "chroma",
        vicut_core::EffectType::Hsl => "hsl",
        vicut_core::EffectType::Curves => "curves",
        vicut_core::EffectType::Wheels => "wheels",
        vicut_core::EffectType::Lut => "lut",
        vicut_core::EffectType::Highlights => "highlights",
        vicut_core::EffectType::Shadows => "shadows",
        vicut_core::EffectType::Whites => "whites",
        vicut_core::EffectType::Blacks => "blacks",
        vicut_core::EffectType::Vibrance => "vibrance",
    };

    let mut obj = serde_json::json!({
        "id": effect.id,
        "type": type_str,
        "amount": effect.amount,
    });

    if let Some(opacity) = effect.opacity {
        obj["opacity"] = serde_json::json!(opacity);
    }
    if let Some(mask) = &effect.mask {
        obj["mask"] = serde_json::json!({
            "kind": match mask.kind {
                vicut_core::MaskKind::Rect => "rect",
                vicut_core::MaskKind::Ellipse => "ellipse",
            },
            "x": mask.x,
            "y": mask.y,
            "w": mask.w,
            "h": mask.h,
            "feather": mask.feather,
            "invert": mask.invert,
            "rotation": mask.rotation,
        });
    }
    if let Some(params) = &effect.params {
        obj["params"] = effect_params_to_json(params);
    }

    obj
}

fn effect_params_to_json(params: &vicut_core::EffectParams) -> Value {
    let mut obj = serde_json::Map::new();

    if let Some(color) = &params.color {
        obj.insert("color".to_string(), serde_json::json!(color));
    }
    if let Some(smooth) = params.smooth {
        obj.insert("smooth".to_string(), serde_json::json!(smooth));
    }
    if let Some(saturation) = params.saturation {
        obj.insert("saturation".to_string(), serde_json::json!(saturation));
    }
    if let Some(lightness) = params.lightness {
        obj.insert("lightness".to_string(), serde_json::json!(lightness));
    }
    if let Some(lut_preset) = &params.lut_preset {
        obj.insert("lutPreset".to_string(), serde_json::json!(lut_preset));
    }
    if let Some(lut) = &params.lut {
        obj.insert(
            "lut".to_string(),
            serde_json::json!({
                "size": lut.size,
                "table": lut.table,
                "title": lut.title,
            }),
        );
    }
    if let Some(curve) = &params.curve {
        let mut curve_obj = serde_json::Map::new();
        if !curve.master.is_empty() {
            curve_obj.insert("master".to_string(), curve_points_to_json(&curve.master));
        }
        if !curve.r.is_empty() {
            curve_obj.insert("r".to_string(), curve_points_to_json(&curve.r));
        }
        if !curve.g.is_empty() {
            curve_obj.insert("g".to_string(), curve_points_to_json(&curve.g));
        }
        if !curve.b.is_empty() {
            curve_obj.insert("b".to_string(), curve_points_to_json(&curve.b));
        }
        if !curve_obj.is_empty() {
            obj.insert("curve".to_string(), serde_json::Value::Object(curve_obj));
        }
    }
    if let Some(wheels) = &params.wheels {
        obj.insert(
            "wheels".to_string(),
            serde_json::json!({
                "lift": wheels.lift,
                "gamma": wheels.gamma,
                "gain": wheels.gain,
            }),
        );
    }

    serde_json::Value::Object(obj)
}

fn curve_points_to_json(points: &[vicut_core::CurvePoint]) -> Value {
    Value::Array(
        points
            .iter()
            .map(|p| serde_json::json!({ "x": p.x, "y": p.y }))
            .collect(),
    )
}

fn transform_to_json(transform: &vicut_core::ClipTransform) -> Option<Value> {
    let mut obj = serde_json::Map::new();
    let mut has_any = false;
    macro_rules! opt {
        ($name:expr, $val:expr) => {
            if let Some(v) = $val {
                obj.insert($name.to_string(), serde_json::json!(v));
                has_any = true;
            }
        };
    }
    opt!("x", transform.x);
    opt!("y", transform.y);
    opt!("scale", transform.scale);
    opt!("scaleX", transform.scale_x);
    opt!("scaleY", transform.scale_y);
    opt!("rotation", transform.rotation);
    opt!("anchorX", transform.anchor_x);
    opt!("anchorY", transform.anchor_y);
    opt!("opacity", transform.opacity);
    opt!("cropLeft", transform.crop_left);
    opt!("cropTop", transform.crop_top);
    opt!("cropRight", transform.crop_right);
    opt!("cropBottom", transform.crop_bottom);
    if transform.flip_h {
        obj.insert("flipH".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if transform.flip_v {
        obj.insert("flipV".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if transform.blend != vicut_core::BlendMode::Normal {
        obj.insert(
            "blend".to_string(),
            serde_json::json!(match transform.blend {
                vicut_core::BlendMode::Normal => "normal",
                vicut_core::BlendMode::Multiply => "multiply",
                vicut_core::BlendMode::Screen => "screen",
                vicut_core::BlendMode::Overlay => "overlay",
                vicut_core::BlendMode::Darken => "darken",
                vicut_core::BlendMode::Lighten => "lighten",
                vicut_core::BlendMode::Difference => "difference",
            }),
        );
        has_any = true;
    }
    if has_any {
        Some(Value::Object(obj))
    } else {
        None
    }
}

fn time_map_to_json(time_map: &vicut_core::ClipTimeMap) -> Option<Value> {
    let mut obj = serde_json::Map::new();
    let mut has_any = false;
    if time_map.reverse {
        obj.insert("reverse".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if time_map.freeze {
        obj.insert("freeze".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if let Some(freeze_offset) = time_map.freeze_offset {
        obj.insert(
            "freezeOffset".to_string(),
            serde_json::json!(freeze_offset.as_ticks()),
        );
        has_any = true;
    }
    if !time_map.speed_keys.is_empty() {
        obj.insert(
            "speedKeys".to_string(),
            Value::Array(
                time_map
                    .speed_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({
                            "id": k.id, "time": k.time.as_ticks(), "speed": k.speed,
                        })
                    })
                    .collect(),
            ),
        );
        has_any = true;
    }
    if !time_map.remap_keys.is_empty() {
        obj.insert(
            "remapKeys".to_string(),
            Value::Array(
                time_map
                    .remap_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({
                            "id": k.id, "time": k.time.as_ticks(), "source": k.source.as_ticks(),
                        })
                    })
                    .collect(),
            ),
        );
        has_any = true;
    }
    if has_any {
        Some(Value::Object(obj))
    } else {
        None
    }
}

fn text_style_to_json(text: &vicut_core::TextStyle) -> Value {
    serde_json::json!({
        "text": text.text,
        "fontFamily": text.font_family,
        "fontSizePx": text.font_size_px,
        "fontWeight": text.font_weight,
        "align": match text.align {
            vicut_core::TextAlign::Left => "left",
            vicut_core::TextAlign::Center => "center",
            vicut_core::TextAlign::Right => "right",
        },
        "color": text.color,
        "stroke": text.stroke.as_ref().map(|s| serde_json::json!({
            "color": s.color, "widthPx": s.width_px,
        })),
        "shadow": text.shadow.as_ref().map(|s| serde_json::json!({
            "color": s.color, "blurPx": s.blur_px, "offsetX": s.offset_x, "offsetY": s.offset_y,
        })),
        "background": text.background.as_ref().map(|b| serde_json::json!({
            "color": b.color, "paddingPx": b.padding_px, "radiusPx": b.radius_px,
        })),
        "position": { "x": text.position.x, "y": text.position.y },
        "anchor": text.anchor.as_ref().map(|a| serde_json::json!({ "x": a.x, "y": a.y })),
        "maxWidthFrac": text.max_width_frac,
        "lineHeight": text.line_height,
    })
}

fn caption_style_to_json(style: &vicut_core::CaptionStyle) -> Value {
    serde_json::json!({
        "fontFamily": style.font_family,
        "fontSizePx": style.font_size_px,
        "fontWeight": style.font_weight,
        "align": match style.align {
            vicut_core::TextAlign::Left => "left",
            vicut_core::TextAlign::Center => "center",
            vicut_core::TextAlign::Right => "right",
        },
        "color": style.color,
        "backgroundColor": style.background_color,
        "backgroundOpacity": style.background_opacity,
        "stroke": style.stroke.as_ref().map(|s| serde_json::json!({
            "color": s.color, "widthPx": s.width_px,
        })),
        "shadow": style.shadow.as_ref().map(|s| serde_json::json!({
            "color": s.color, "blurPx": s.blur_px, "offsetX": s.offset_x, "offsetY": s.offset_y,
        })),
        "placement": match style.placement {
            vicut_core::CaptionPlacement::Bottom => "bottom",
            vicut_core::CaptionPlacement::Top => "top",
        },
    })
}
