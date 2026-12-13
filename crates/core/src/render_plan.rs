//! Canonical render plan: the deterministic snapshot a renderer consumes.
//!
//! This is the single source of truth shared by the desktop app and the
//! headless CLI (and the plugin render bridge):
//! - [`build_render_plan`] snapshots canvas, lane state in paint order,
//!   per-clip timing/source windows, asset identity, keyframes, effects,
//!   captions, transitions, grades and adjustments into plain data, so
//!   rendering never touches UI state.
//! - Determinism: lanes carry an explicit `order`, segments sort by
//!   `(start, track_order, clip_id)`, captions/transitions/adjustments sort
//!   by their documented keys. [`hash_render_plan`] is the FNV-1a hex of the
//!   canonical JSON (`fnv1a_........`) for change detection and cache keys.
//! - [`render_plan_to_edl`] prints the `# VICUT EDL v4` handoff with the
//!   shared header/canvas/duration lines.
//!
//! Clip payloads (keyframes, effects, transform, time map, text) are core
//! document data, but their JSON dialect is owned by each frontend: callers
//! inject a [`RenderJson`] implementation so the desktop keeps the
//! project-file dialect while the CLI keeps its own without duplicating the
//! timeline evaluation (track order, compound expansion, multicam
//! resolution, sorting) below.

use serde_json::Value;

use crate::advanced::{adjustment_effective_effects, expand_compound, resolve_multicam_source};
use crate::time::TICKS_PER_SECOND;
use crate::{
    Background, CaptionCue, CaptionStyle, Clip, ClipTimeMap, ClipTransform, ClipTransition, Effect,
    FrameRate, Keyframe, MediaTime, Project, TextStyle, TrackKind,
};

/// Render-plan schema version. Matches the web `RenderPlan.version`.
pub const RENDER_PLAN_VERSION: u32 = 4;

/// Ticks → seconds (the EDL and any time display use this).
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

/// JSON dialect for the core document values a render plan carries.
///
/// The timeline evaluation is shared; each frontend supplies the serializer
/// that matches its project-file dialect so plan output stays byte-compatible
/// with what that frontend already produced.
pub trait RenderJson {
    fn keyframes(&self, keyframes: &[Keyframe]) -> Value;
    fn effect(&self, effect: &Effect) -> Value;
    fn transform(&self, transform: &ClipTransform) -> Option<Value>;
    fn time_map(&self, time_map: &ClipTimeMap) -> Option<Value>;
    fn text(&self, text: &TextStyle) -> Value;
    fn caption_style(&self, style: &CaptionStyle) -> Value;
}

/// Project duration in ticks (max clip end across every lane).
#[must_use]
pub fn project_duration_ticks(project: &Project) -> i64 {
    project.tracks.duration().as_ticks()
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
pub fn build_render_plan(project: &Project, json: &dyn RenderJson) -> RenderPlan {
    let order = render_track_order(project);

    let mut tracks: Vec<RenderTrackState> = Vec::new();
    let mut push_track = |track: &crate::Track| {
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
    let mut all_lanes: Vec<&crate::Track> = vec![&project.tracks.main];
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
                    effects: adjustment_effective_effects(adjustment)
                        .iter()
                        .map(|effect| json.effect(effect))
                        .collect(),
                    strength: adjustment.strength.unwrap_or(1.0),
                });
                continue;
            }
            if let Some(compound) = &clip.compound {
                for expanded in expand_compound(clip.start, clip.duration, &compound.clips) {
                    // Pseudo-clips render like leaves; the id/name trace the
                    // container (same provenance rule as the web expansion).
                    let pseudo = Clip {
                        id: expanded.id.clone(),
                        track_id: track.id.clone(),
                        name: expanded.name.clone(),
                        start: expanded.start,
                        duration: expanded.duration,
                        source_in: expanded.source_in,
                        speed: expanded.speed,
                        volume: expanded.volume,
                        fade_in: MediaTime::ZERO,
                        fade_out: MediaTime::ZERO,
                        asset_id: expanded.asset_id.clone(),
                        keyframes: Vec::new(),
                        effects: Vec::new(),
                        transform: ClipTransform::default(),
                        time_map: ClipTimeMap::default(),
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
                        json,
                    ));
                }
                continue;
            }
            segments.push(segment_for(
                clip,
                &track.id,
                track.kind,
                track_order,
                None,
                json,
            ));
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
        caption_style: project
            .caption_style
            .as_ref()
            .map(|style| json.caption_style(style)),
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
    json: &dyn RenderJson,
) -> RenderSegment {
    // Multicam resolves to the active angle's media here, so segments,
    // hashes, and the EDL all see the cut angle.
    let (asset_id, source_in) = match clip.multicam.as_ref().and_then(resolve_multicam_source) {
        Some(angle) => (angle.asset_id.clone(), angle.source_in.as_ticks()),
        None => (clip.asset_id.clone(), clip.source_in.as_ticks()),
    };
    let multicam = clip.multicam.as_ref().and_then(|mc| {
        resolve_multicam_source(mc).map(|angle| RenderMulticam {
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
        keyframes: json.keyframes(&clip.keyframes),
        effects: clip
            .effects
            .iter()
            .map(|effect| json.effect(effect))
            .collect(),
        transform: json.transform(&clip.transform),
        time_map: json.time_map(&clip.time_map),
        text: clip.text.as_ref().map(|text| json.text(text)),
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
    // Canonical: re-serialize through Value so map keys sort.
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
/// Same `# VICUT EDL v4` header shape as the web printer.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CaptionCue, ClipTimeMap, ClipTransform, Easing, FrameRate, Keyframe, MediaTime, Project,
        TextAlign, TextStyle, Track,
    };

    /// Core project-file dialect: the serializer the shared tests exercise.
    struct ProjectIoJson;

    impl RenderJson for ProjectIoJson {
        fn keyframes(&self, keyframes: &[Keyframe]) -> Value {
            Value::Object(crate::project_io::keyframes_to_json(keyframes))
        }

        fn effect(&self, effect: &Effect) -> Value {
            crate::project_io::effect_to_json(effect)
        }

        fn transform(&self, transform: &ClipTransform) -> Option<Value> {
            crate::project_io::transform_to_json(transform)
        }

        fn time_map(&self, time_map: &ClipTimeMap) -> Option<Value> {
            crate::project_io::time_map_to_json(time_map)
        }

        fn text(&self, text: &TextStyle) -> Value {
            crate::project_io::text_style_to_json(text)
        }

        fn caption_style(&self, style: &CaptionStyle) -> Value {
            crate::project_io::caption_style_to_json(style)
        }
    }

    fn leaf_clip(id: &str, track_id: &str, start: i64, duration: i64) -> Clip {
        Clip {
            id: id.to_string(),
            track_id: track_id.to_string(),
            name: id.to_string(),
            start: MediaTime::from_ticks(start),
            duration: MediaTime::from_ticks(duration),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            fade_in: MediaTime::ZERO,
            fade_out: MediaTime::ZERO,
            asset_id: Some("asset_1".to_string()),
            keyframes: Vec::new(),
            effects: Vec::new(),
            transform: ClipTransform::default(),
            time_map: ClipTimeMap::default(),
            text: None,
            compound: None,
            adjustment: None,
            tracking: None,
            multicam: None,
            link_group_id: None,
            color_label: None,
        }
    }

    fn demo_project() -> Project {
        let mut project = Project::new("proj_1", "Demo", 1920, 1080, FrameRate::fps30(), "main")
            .expect("project");
        project
            .tracks
            .main
            .add_clip(leaf_clip("b", "main", 60_000, 60_000))
            .expect("clip");
        project
            .tracks
            .main
            .add_clip(leaf_clip("a", "main", 0, 60_000))
            .expect("clip");
        project.transitions.push(ClipTransition {
            id: "t1".to_string(),
            track_id: "main".to_string(),
            at: MediaTime::from_ticks(60_000),
            duration: MediaTime::from_ticks(12_000),
            kind: crate::TransitionType::CrossDissolve,
            direction: None,
        });
        project
    }

    #[test]
    fn track_order_is_main_overlays_then_audio() {
        let mut project = demo_project();
        project
            .tracks
            .overlay
            .push(Track::new("overlay_a", TrackKind::Overlay, "A"));
        project
            .tracks
            .overlay
            .push(Track::new("overlay_b", TrackKind::Overlay, "B"));
        project
            .tracks
            .audio
            .push(Track::new("audio_a", TrackKind::Audio, "Audio"));
        let order = render_track_order(&project);
        assert_eq!(order["main"], 0);
        assert_eq!(order["overlay_a"], 1);
        assert_eq!(order["overlay_b"], 2);
        assert_eq!(order["audio_a"], 3);

        let plan = build_render_plan(&project, &ProjectIoJson);
        let ids: Vec<&str> = plan.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["main", "overlay_a", "overlay_b", "audio_a"]);
    }

    #[test]
    fn plan_is_deterministic() {
        let project = demo_project();
        let plan = build_render_plan(&project, &ProjectIoJson);
        assert_eq!(plan.version, RENDER_PLAN_VERSION);
        // Segments sort by (start, order, id) regardless of insertion order.
        assert_eq!(plan.segments[0].clip_id, "a");
        assert_eq!(plan.segments[1].clip_id, "b");
        assert_eq!(plan.duration_ticks, 120_000);
        let reparsed = build_render_plan(&project, &ProjectIoJson);
        assert_eq!(hash_render_plan(&plan), hash_render_plan(&reparsed));
    }

    #[test]
    fn segment_carries_timing_and_source_window() {
        let project = demo_project();
        let plan = build_render_plan(&project, &ProjectIoJson);
        let segment = &plan.segments[0];
        assert_eq!(segment.track_id, "main");
        assert_eq!(segment.track_kind, TrackKind::Main);
        assert_eq!(segment.track_order, 0);
        assert_eq!((segment.start_ticks, segment.end_ticks), (0, 60_000));
        assert_eq!(segment.duration_ticks, 60_000);
        assert_eq!(segment.source_in_ticks, 0);
        assert_eq!(segment.source_out_ticks, 60_000);
        assert_eq!(segment.asset_id.as_deref(), Some("asset_1"));
        assert!(segment.compound_id.is_none());
    }

    #[test]
    fn compound_expands_with_container_provenance() {
        let mut project = demo_project();
        let mut container = leaf_clip("nest", "main", 0, 60_000);
        container.asset_id = None;
        container.compound = Some(crate::CompoundContent {
            clips: vec![crate::CompoundChild {
                id: "child".to_string(),
                name: "Child".to_string(),
                start: MediaTime::ZERO,
                duration: MediaTime::from_ticks(60_000),
                source_in: MediaTime::ZERO,
                speed: 1.0,
                volume: 1.0,
                asset_id: Some("asset_1".to_string()),
            }],
        });
        project.tracks.main.clips.push(container);
        let plan = build_render_plan(&project, &ProjectIoJson);
        let nested: Vec<&RenderSegment> = plan
            .segments
            .iter()
            .filter(|s| s.compound_id.is_some())
            .collect();
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].clip_id, "child");
        assert_eq!(nested[0].compound_id.as_deref(), Some("nest"));
        assert_eq!(nested[0].compound_name.as_deref(), Some("nest"));
    }

    #[test]
    fn adjustment_layers_become_grades_not_segments() {
        let mut project = demo_project();
        let mut grade = leaf_clip("grade", "main", 0, 60_000);
        grade.asset_id = None;
        grade.adjustment = Some(crate::AdjustmentContent {
            effects: vec![crate::Effect {
                id: "grade-brightness".to_string(),
                effect_type: crate::EffectType::Brightness,
                amount: 0.2,
                opacity: None,
                mask: None,
                params: None,
            }],
            strength: Some(0.5),
        });
        project.tracks.main.clips.push(grade);
        let plan = build_render_plan(&project, &ProjectIoJson);
        assert!(plan.segments.iter().all(|s| s.clip_id != "grade"));
        assert_eq!(plan.adjustments.len(), 1);
        assert_eq!(plan.adjustments[0].clip_id, "grade");
        assert_eq!(plan.adjustments[0].effects.len(), 1);
        assert!((plan.adjustments[0].strength - 0.5).abs() < 1e-6);
    }

    #[test]
    fn captions_and_transitions_sort_deterministically() {
        let mut project = demo_project();
        project.captions = vec![
            CaptionCue {
                id: "c2".to_string(),
                start: MediaTime::from_ticks(20_000),
                end: MediaTime::from_ticks(40_000),
                text: "second".to_string(),
            },
            CaptionCue {
                id: "c1".to_string(),
                start: MediaTime::from_ticks(0),
                end: MediaTime::from_ticks(20_000),
                text: "first".to_string(),
            },
        ];
        project.caption_style = Some(CaptionStyle {
            align: TextAlign::Center,
            ..CaptionStyle::default()
        });
        let plan = build_render_plan(&project, &ProjectIoJson);
        let ids: Vec<&str> = plan.captions.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["c1", "c2"]);
        assert!(plan.caption_style.is_some());
    }

    #[test]
    fn keyframes_are_grouped_by_prop() {
        let mut project = demo_project();
        let mut clip = leaf_clip("animated", "main", 120_000, 60_000);
        clip.keyframes = vec![
            Keyframe {
                id: "kf-opacity".to_string(),
                prop: crate::AnimProp::Opacity,
                time: MediaTime::from_ticks(120_000),
                value: 0.0,
                easing: Easing::Linear,
            },
            Keyframe {
                id: "kf-scale".to_string(),
                prop: crate::AnimProp::Scale,
                time: MediaTime::from_ticks(150_000),
                value: 1.5,
                easing: Easing::EaseInOut,
            },
        ];
        project.tracks.main.clips.push(clip);
        let plan = build_render_plan(&project, &ProjectIoJson);
        let segment = plan
            .segments
            .iter()
            .find(|s| s.clip_id == "animated")
            .expect("animated segment");
        let keys = segment.keyframes.as_object().expect("keyframe map");
        assert_eq!(keys.len(), 2);
        assert_eq!(keys["opacity"].as_array().map(Vec::len), Some(1));
        assert_eq!(keys["scale"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn plan_json_round_trips() {
        let plan = build_render_plan(&demo_project(), &ProjectIoJson);
        let json = render_plan_to_json(&plan);
        let parsed: Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(parsed["version"], 4);
        assert_eq!(parsed["segments"].as_array().map(Vec::len), Some(2));
        assert_eq!(parsed["tracks"][0]["kind"], "main");
    }

    #[test]
    fn hash_shape_matches_web() {
        let plan = build_render_plan(&demo_project(), &ProjectIoJson);
        let hash = hash_render_plan(&plan);
        assert!(hash.starts_with("fnv1a_"));
        assert_eq!(hash.len(), "fnv1a_".len() + 8);
    }

    #[test]
    fn edl_header_matches_web_shape() {
        let plan = build_render_plan(&demo_project(), &ProjectIoJson);
        let edl = render_plan_to_edl(&plan);
        assert!(edl.starts_with("# VICUT EDL v4 — Demo (proj_1)"));
        assert!(edl.contains("# canvas 1920x1080 @ 30/1fps"));
        assert!(edl.contains("# duration 1.000s"));
        assert!(edl.contains("asset asset_1"));
        assert!(edl.contains("## lane 0 [main] Main (audible,visible)"));
    }
}
