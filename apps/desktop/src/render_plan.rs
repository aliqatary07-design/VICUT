//! Desktop render plan + EDL — export integration at the document level.
//!
//! Mirrors `apps/web/src/lib/editor/export.ts` (`buildRenderPlan`,
//! `hashRenderPlan`, `renderPlanToEDL`):
//! - [`build_render_plan`] snapshots everything a renderer needs into plain
//!   data (canvas, lane state in paint order, per-clip timing/source windows,
//!   asset identity, keyframes, effects, captions, transitions, grades), so
//!   rendering never touches UI state.
//! - Determinism: lanes carry an explicit `order`, segments sort by
//!   `(start, track_order, clip_id)`, keyframes/captions/transitions sort by
//!   their documented keys. `hash_render_plan` is the FNV-1a hex of the
//!   canonical JSON (same `fnv1a_........` shape as the web) for change
//!   detection and cache keys.
//! - [`render_plan_to_edl`] prints the `# VICUT EDL v4` handoff the web
//!   prints, with the same header/canvas/duration lines.
//!
//! Pixel rendering (decoders, FFmpeg) is future work; the plan already
//! carries every input those stages need, and the Export panel writes both
//! artifacts to disk today.

use serde_json::Value;
use vicut_core::render_plan::{RenderJson, RenderPlan, build_render_plan as build_shared_plan};
use vicut_core::{
    Background, CaptionStyle, Clip, ClipTimeMap, ClipTransform, ClipTransition, Effect, Keyframe,
    Project, TextStyle,
};

pub use vicut_core::render_plan::{render_plan_to_edl, render_plan_to_json};

/// Snapshot everything a renderer needs (pure; never touches UI state).
///
/// Timeline evaluation is shared in [`vicut_core::render_plan`]; the
/// desktop supplies its project-file JSON dialect.
#[must_use]
pub fn build_render_plan(project: &Project) -> RenderPlan {
    build_shared_plan(project, &DesktopRenderJson)
}

/// Desktop project-file JSON dialect for the shared render plan.
struct DesktopRenderJson;

impl RenderJson for DesktopRenderJson {
    fn keyframes(&self, keyframes: &[Keyframe]) -> Value {
        Value::Object(crate::project_file::keyframes_to_json(keyframes))
    }

    fn effect(&self, effect: &Effect) -> Value {
        crate::project_file::effect_to_json(effect)
    }

    fn transform(&self, transform: &ClipTransform) -> Option<Value> {
        crate::project_file::transform_to_json(transform)
    }

    fn time_map(&self, time_map: &ClipTimeMap) -> Option<Value> {
        crate::project_file::time_map_to_json(time_map)
    }

    fn text(&self, text: &TextStyle) -> Value {
        crate::project_file::text_style_to_json(text)
    }

    fn caption_style(&self, style: &CaptionStyle) -> Value {
        crate::project_file::caption_style_to_json(style)
    }
}

/// Pure adapter from the core document + session bin to vicut-media's
/// decoupled [`vicut_media::ExportSpec`] (plain i64 ticks, no GPUI/core
/// types leak into the media engine).
///
/// Mapping policy:
/// - total duration and canvas/fps come from the project; the canvas must
///   be even-sized (MP4/yuv420p constraint) or this returns `Err`;
/// - video lanes composite in render order (main bottom, overlays above)
///   as ascending `z_index`; muted/invisible lanes are skipped;
/// - multicam clips resolve to the active angle, compounds expand to
///   their children (fades zeroed, parent opacity); adjustment clips are
///   skipped (preview-only grade fold), text clips become `drawtext`
///   overlays instead of decode segments;
/// - a clip's color grade (its Exposure/Brightness/Contrast/Saturate/
///   Temperature effects) rides on its segment; transitions extend the
///   neighbouring segments by up to half their window into available
///   source handles so the centered core window can render;
/// - a clip whose `asset_id` cannot be resolved in the bin is a hard
///   error (never a silent drop); clips with no asset at all (title
///   cards) produce no segment. `font_file` must exist whenever the
///   timeline holds a text clip, or this returns `Err`.
pub fn build_export_spec(
    project: &Project,
    assets: &[crate::media::DesktopAsset],
    font_file: &std::path::Path,
    preset: vicut_media::ExportPreset,
    output_path: std::path::PathBuf,
) -> Result<vicut_media::ExportSpec, String> {
    let total_duration_ticks = crate::timeline_state::project_duration_ticks(project);
    if total_duration_ticks <= 0 {
        return Err("cannot export an empty timeline".to_string());
    }
    if project.width == 0
        || project.height == 0
        || project.width % 2 != 0
        || project.height % 2 != 0
    {
        return Err(format!(
            "canvas {}x{} must be positive and even-sized for MP4 export",
            project.width, project.height
        ));
    }
    let background_hex = match &project.background {
        Some(Background::Color(hex)) => hex.clone(),
        Some(Background::Gradient { from, .. }) => from.clone(),
        None => "000000".to_string(),
    };
    // Missing-on-disk assets resolve to None here, so every caller fails
    // loudly with `missing_asset` instead of encoding a dead path.
    let asset_path = |asset_id: &str| {
        assets
            .iter()
            .find(|a| a.id == asset_id)
            .filter(|a| !a.missing)
            .map(|a| a.path.clone())
    };
    let missing_asset = |clip_id: &str, asset_id: &str| {
        format!(
            "clip {clip_id} references missing asset {asset_id} — relink or reimport the media before exporting"
        )
    };
    // Active-angle media for multicam clips, the clip's own asset otherwise.
    let resolved = |clip: &Clip| -> Option<(String, vicut_core::MediaTime)> {
        match clip
            .multicam
            .as_ref()
            .and_then(vicut_core::resolve_multicam_source)
        {
            Some(angle) => angle.asset_id.clone().map(|id| (id, angle.source_in)),
            None => clip.asset_id.clone().map(|id| (id, clip.source_in)),
        }
    };

    let mut video_segments = Vec::new();
    let mut text_overlays: Vec<vicut_media::ExportTextOverlay> = Vec::new();
    let mut video_lanes: Vec<&vicut_core::Track> = vec![&project.tracks.main];
    video_lanes.extend(project.tracks.overlay.iter());
    for (order, track) in video_lanes.iter().enumerate() {
        if track.muted || !track.visible {
            continue;
        }
        for clip in &track.clips {
            let opacity = vicut_core::resolve_motion(
                clip.start,
                &clip.keyframes,
                &clip.transform,
                clip.start,
            )
            .opacity
            .clamp(0.0, 1.0);
            if let Some(compound) = &clip.compound {
                for expanded in
                    vicut_core::expand_compound(clip.start, clip.duration, &compound.clips)
                {
                    let Some(asset_id) = expanded.asset_id.clone() else {
                        continue;
                    };
                    let Some(path) = asset_path(&asset_id) else {
                        return Err(missing_asset(&clip.id, &asset_id));
                    };
                    video_segments.push(vicut_media::ExportVideoSegment {
                        path,
                        timeline_start_ticks: expanded.start.as_ticks(),
                        duration_ticks: expanded.duration.as_ticks(),
                        source_in_ticks: expanded.source_in.as_ticks(),
                        speed: expanded.speed as f64,
                        opacity,
                        fade_in_ticks: 0,
                        fade_out_ticks: 0,
                        z_index: order as i32,
                        grade: None,
                        transition_in: None,
                        transition_out: None,
                    });
                }
                continue;
            }
            if let Some(style) = &clip.text {
                let anchor = style
                    .anchor
                    .clone()
                    .unwrap_or(vicut_core::TextPosition { x: 0.5, y: 0.5 });
                text_overlays.push(vicut_media::ExportTextOverlay {
                    text: vicut_text::shape_caption_text(&style.text),
                    font_file: font_file.to_path_buf(),
                    // Styles are authored against a 1920-wide reference
                    // canvas; scale to the actual export width.
                    font_size_px: style.font_size_px * (project.width as f32 / 1920.0),
                    color_hex: style.color.clone(),
                    position_x: style.position.x,
                    position_y: style.position.y,
                    anchor_x: anchor.x,
                    anchor_y: anchor.y,
                    box_color: style
                        .background
                        .as_ref()
                        .map(|background| background.color.clone()),
                    box_padding_px: style
                        .background
                        .as_ref()
                        .and_then(|background| background.padding_px)
                        .unwrap_or(10.0),
                    start_ticks: clip.start.as_ticks(),
                    end_ticks: clip.end().as_ticks(),
                });
                continue;
            }
            if clip.adjustment.is_some() {
                continue;
            }
            let Some((asset_id, source_in)) = resolved(clip) else {
                continue;
            };
            let Some(path) = asset_path(&asset_id) else {
                return Err(missing_asset(&clip.id, &asset_id));
            };
            let grade = media_grade(&vicut_core::ColorGrade::from_effects(&clip.effects));
            let speed = clip.speed as f64;
            let mut seg_start = clip.start.as_ticks();
            let mut seg_duration = clip.duration.as_ticks();
            let mut seg_source_in = source_in.as_ticks();
            let mut transition_in = None;
            if let Some(transition) =
                active_transition_at(&project.transitions, track, clip.start.as_ticks())
            {
                // Centered window: extend into the incoming source handle.
                let half = transition.duration.as_ticks() / 2;
                let max_ext = ((seg_source_in as f64 / speed).floor()).max(0.0) as i64;
                let ext = half.min(max_ext).min(seg_start).min(seg_duration);
                seg_start -= ext;
                seg_source_in = seg_source_in.saturating_sub((ext as f64 * speed).round() as i64);
                seg_duration += ext;
                transition_in = Some(media_transition(transition));
            }
            let mut transition_out = None;
            if let Some(transition) =
                active_transition_at(&project.transitions, track, clip.end().as_ticks())
            {
                // Centered window: extend into the outgoing source handle
                // (bounded by the asset's remaining media and the timeline).
                let half = transition.duration.as_ticks() / 2;
                let mut ext = half;
                let source_end =
                    source_in.as_ticks() + (clip.duration.as_ticks() as f64 * speed).round() as i64;
                if let Some(asset_duration) = assets
                    .iter()
                    .find(|asset| asset.id == asset_id)
                    .map(|asset| asset.duration_ticks)
                    .filter(|duration| *duration > 0)
                {
                    let remaining = asset_duration - source_end;
                    let max_ext = ((remaining as f64 / speed).floor()).max(0.0) as i64;
                    ext = ext.min(max_ext);
                }
                ext = ext
                    .min((total_duration_ticks - clip.end().as_ticks()).max(0))
                    .min(seg_duration);
                seg_duration += ext;
                transition_out = Some(media_transition(transition));
            }
            video_segments.push(vicut_media::ExportVideoSegment {
                path,
                timeline_start_ticks: seg_start,
                duration_ticks: seg_duration,
                source_in_ticks: seg_source_in,
                speed,
                opacity,
                fade_in_ticks: clip.fade_in.as_ticks(),
                fade_out_ticks: clip.fade_out.as_ticks(),
                z_index: order as i32,
                grade,
                transition_in,
                transition_out,
            });
        }
    }

    let mut audio_segments = Vec::new();
    for track in &project.tracks.audio {
        if track.muted {
            continue;
        }
        for clip in &track.clips {
            if let Some(compound) = &clip.compound {
                for expanded in
                    vicut_core::expand_compound(clip.start, clip.duration, &compound.clips)
                {
                    let Some(asset_id) = expanded.asset_id.clone() else {
                        continue;
                    };
                    let Some(path) = asset_path(&asset_id) else {
                        return Err(missing_asset(&clip.id, &asset_id));
                    };
                    audio_segments.push(vicut_media::ExportAudioSegment {
                        path,
                        timeline_start_ticks: expanded.start.as_ticks(),
                        duration_ticks: expanded.duration.as_ticks(),
                        source_in_ticks: expanded.source_in.as_ticks(),
                        speed: expanded.speed as f64,
                        volume: expanded.volume,
                        fade_in_ticks: 0,
                        fade_out_ticks: 0,
                    });
                }
                continue;
            }
            if clip.adjustment.is_some() || clip.text.is_some() {
                continue;
            }
            let Some((asset_id, source_in)) = resolved(clip) else {
                continue;
            };
            let Some(path) = asset_path(&asset_id) else {
                return Err(missing_asset(&clip.id, &asset_id));
            };
            audio_segments.push(vicut_media::ExportAudioSegment {
                path,
                timeline_start_ticks: clip.start.as_ticks(),
                duration_ticks: clip.duration.as_ticks(),
                source_in_ticks: source_in.as_ticks(),
                speed: clip.speed as f64,
                volume: clip.volume,
                fade_in_ticks: clip.fade_in.as_ticks(),
                fade_out_ticks: clip.fade_out.as_ticks(),
            });
        }
    }

    if !text_overlays.is_empty() && !font_file.is_file() {
        return Err(format!(
            "text clips need a font file for export — set one in Settings → Engine \
             (Text font) or install a system font (looked for {})",
            font_file.display()
        ));
    }

    Ok(vicut_media::ExportSpec {
        total_duration_ticks,
        background_hex,
        // The preset overrides canvas/codec on a copy — the project
        // itself is never mutated by an export choice.
        settings: preset.apply(vicut_media::ExportSettings {
            width: project.width,
            height: project.height,
            fps_num: project.fps.numerator,
            fps_den: project.fps.denominator.max(1),
            ..vicut_media::ExportSettings::default()
        }),
        video_segments,
        audio_segments,
        text_overlays,
        output_path,
    })
}

/// Copy a core grade into the media engine's mirror type (`None` when the
/// grade is the identity, so export chains stay untouched).
fn media_grade(grade: &vicut_core::ColorGrade) -> Option<vicut_media::ColorGrade> {
    if grade.is_identity() {
        None
    } else {
        Some(vicut_media::ColorGrade {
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
        })
    }
}

/// Copy a core transition into the media engine's decoupled mirror type.
fn media_transition(transition: &ClipTransition) -> vicut_media::ExportTransition {
    vicut_media::ExportTransition {
        kind: match transition.kind {
            vicut_core::TransitionType::CrossDissolve => vicut_media::TransitionKind::CrossDissolve,
            vicut_core::TransitionType::Fade => vicut_media::TransitionKind::Fade,
            vicut_core::TransitionType::Wipe => vicut_media::TransitionKind::Wipe,
            vicut_core::TransitionType::Slide => vicut_media::TransitionKind::Slide,
            vicut_core::TransitionType::Zoom => vicut_media::TransitionKind::Zoom,
            vicut_core::TransitionType::Blur => vicut_media::TransitionKind::Blur,
        },
        direction: match vicut_core::transition_direction_of(transition) {
            vicut_core::TransitionDirection::Left => vicut_media::TransitionDirection::Left,
            vicut_core::TransitionDirection::Right => vicut_media::TransitionDirection::Right,
            vicut_core::TransitionDirection::Up => vicut_media::TransitionDirection::Up,
            vicut_core::TransitionDirection::Down => vicut_media::TransitionDirection::Down,
        },
        duration_ticks: transition.duration.as_ticks(),
    }
}

/// The non-dangling transition anchored at `at` on `track`, if any. Dangling
/// placements render as hard cuts (the core preserves them for undo), so
/// they contribute no export transition.
fn active_transition_at<'a>(
    transitions: &'a [ClipTransition],
    track: &vicut_core::Track,
    at: i64,
) -> Option<&'a ClipTransition> {
    transitions.iter().find(|transition| {
        transition.track_id == track.id
            && transition.at.as_ticks() == at
            && vicut_core::place_transition(&track.clips, transition).kind
                != vicut_core::TransitionPlacementKind::Dangling
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_core::render_plan::{RENDER_PLAN_VERSION, hash_render_plan};
    use vicut_core::{Clip, ClipTimeMap, ClipTransform, FrameRate, MediaTime};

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
            kind: vicut_core::TransitionType::CrossDissolve,
            direction: None,
        });
        project
    }

    #[test]
    fn plan_is_deterministic() {
        let project = demo_project();
        let plan = build_render_plan(&project);
        assert_eq!(plan.version, RENDER_PLAN_VERSION);
        // Segments sort by (start, order, id) regardless of insertion order.
        assert_eq!(plan.segments[0].clip_id, "a");
        assert_eq!(plan.segments[1].clip_id, "b");
        assert_eq!(plan.duration_ticks, 120_000);
        let reparsed = build_render_plan(&project);
        assert_eq!(hash_render_plan(&plan), hash_render_plan(&reparsed));
    }

    #[test]
    fn export_spec_adapter_resolves_assets_and_rejects_missing() {
        let project = demo_project();
        // demo clips reference asset_1, which is not in the session bin yet.
        let err = build_export_spec(
            &project,
            &[],
            std::path::Path::new(""),
            vicut_media::ExportPreset::MatchProject,
            std::path::PathBuf::from("out.mp4"),
        )
        .expect_err("missing asset must fail the adapter");
        assert!(err.contains("asset_1"), "error names the asset: {err}");

        let assets = vec![crate::media::DesktopAsset {
            id: "asset_1".to_string(),
            name: "clip.mp4".to_string(),
            kind: crate::media::MediaKind::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 10,
            path: std::path::PathBuf::from("clip.mp4"),
            duration_ticks: 120_000,
            width: None,
            height: None,
            fps_num: None,
            fps_den: None,
            has_video: true,
            has_audio: false,
            thumbnail: None,
            waveform: None,
            missing: false,
        }];
        let spec = build_export_spec(
            &project,
            &assets,
            std::path::Path::new(""),
            vicut_media::ExportPreset::MatchProject,
            std::path::PathBuf::from("out.mp4"),
        )
        .expect("resolved assets build a spec");
        assert_eq!(spec.total_duration_ticks, 120_000);
        assert_eq!(spec.settings.width, 1920);
        assert_eq!(spec.settings.height, 1080);
        // A destination preset overrides the settings copy only — the
        // project canvas is never mutated by an export choice.
        let reels = build_export_spec(
            &project,
            &assets,
            std::path::Path::new(""),
            vicut_media::ExportPreset::Reels916,
            std::path::PathBuf::from("out.mp4"),
        )
        .expect("reels preset builds a spec");
        assert_eq!((reels.settings.width, reels.settings.height), (1080, 1920));
        assert_eq!((project.width, project.height), (1920, 1080));
        assert_eq!(spec.video_segments.len(), 2);
        assert_eq!(spec.video_segments[0].timeline_start_ticks, 0);
        // The centered 0.1s dissolve at the 60k cut rides on both
        // neighbours: clip a extends 0.05s into its remaining source
        // handle (asset is 120k long), clip b cannot extend (source_in 0).
        let first = &spec.video_segments[0];
        assert_eq!(first.duration_ticks, 66_000);
        let out = first.transition_out.as_ref().expect("outgoing transition");
        assert!(matches!(
            out.kind,
            vicut_media::TransitionKind::CrossDissolve
        ));
        assert_eq!(out.duration_ticks, 12_000);
        let second = &spec.video_segments[1];
        assert_eq!(second.timeline_start_ticks, 60_000);
        assert!(second.transition_in.is_some());
        assert!(spec.text_overlays.is_empty());
    }

    #[test]
    fn export_spec_maps_text_clips_and_requires_a_font() {
        let mut project = demo_project();
        let mut title = leaf_clip("title", "main", 0, 120_000);
        title.asset_id = None;
        title.text = Some(vicut_core::lower_third_preset("Hello VICUT"));
        project.tracks.main.clips.push(title);

        let assets = vec![crate::media::DesktopAsset {
            id: "asset_1".to_string(),
            name: "clip.mp4".to_string(),
            kind: crate::media::MediaKind::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 10,
            path: std::path::PathBuf::from("clip.mp4"),
            duration_ticks: 120_000,
            width: None,
            height: None,
            fps_num: None,
            fps_den: None,
            has_video: true,
            has_audio: false,
            thumbnail: None,
            waveform: None,
            missing: false,
        }];

        // No font configured → loud error, never a silent text drop.
        let err = build_export_spec(
            &project,
            &assets,
            std::path::Path::new(""),
            vicut_media::ExportPreset::MatchProject,
            std::path::PathBuf::from("out.mp4"),
        )
        .expect_err("text clips without a font must fail");
        assert!(err.contains("font"), "error names the font: {err}");

        // An existing (even empty) font file satisfies the adapter; the
        // media layer validates real font bytes at export time.
        let font = std::env::temp_dir().join("vicut-test-font.ttf");
        std::fs::write(&font, b"").expect("font fixture");
        let spec = build_export_spec(
            &project,
            &assets,
            &font,
            vicut_media::ExportPreset::MatchProject,
            std::path::PathBuf::from("out.mp4"),
        )
        .expect("text clip with a font builds a spec");
        let _ = std::fs::remove_file(&font);
        assert_eq!(spec.text_overlays.len(), 1);
        let overlay = &spec.text_overlays[0];
        assert_eq!(overlay.text, "Hello VICUT");
        assert_eq!(overlay.start_ticks, 0);
        assert_eq!(overlay.end_ticks, 120_000);
        // 1920-wide canvas: the 56px reference size passes through unscaled.
        assert!((overlay.font_size_px - 56.0).abs() < 0.01);
        assert!(overlay.box_color.is_some());
    }

    #[test]
    fn hash_shape_matches_web() {
        let plan = build_render_plan(&demo_project());
        let hash = hash_render_plan(&plan);
        assert!(hash.starts_with("fnv1a_"));
        assert_eq!(hash.len(), "fnv1a_".len() + 8);
    }

    #[test]
    fn edl_header_matches_web_shape() {
        let plan = build_render_plan(&demo_project());
        let edl = render_plan_to_edl(&plan);
        assert!(edl.starts_with("# VICUT EDL v4 — Demo (proj_1)"));
        assert!(edl.contains("# canvas 1920x1080 @ 30/1fps"));
        assert!(edl.contains("asset asset_1"));
    }

    #[test]
    fn plan_json_round_trips() {
        let plan = build_render_plan(&demo_project());
        let json = render_plan_to_json(&plan);
        let parsed: Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(parsed["version"], 4);
        assert_eq!(parsed["segments"].as_array().map(Vec::len), Some(2));
    }
}
