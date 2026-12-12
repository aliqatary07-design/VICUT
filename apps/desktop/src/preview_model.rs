//! Desktop preview model — "what is visible at playhead T".
//!
//! Pure composition over the shared core, mirroring the web compositor
//! (`apps/web/src/lib/editor/compositor.ts`) at the document level:
//! - deterministic paint order (main first, then overlays in array order;
//!   audio lanes never form visual layers),
//! - the same mute/solo/visibility rule as [`crate::timeline_state`],
//! - asset identity resolved by id only (ready / missing / unattached),
//! - evaluated per-layer opacity from keyframes + static transform base,
//! - compound expansion and multicam angle resolution shared with export,
//! - adjustment layers collected as grades, not picture.
//!
//! Pixel decoding lives in `vicut-media` (`FfmpegFrameSource`): layers
//! carry the resolved source path + `source_ticks`, and the editor decodes
//! every ready layer in the background and composites them (fade envelopes
//! included in each layer's opacity) into a GPUI `RenderImage`.
//! Document math — timing, ordering, motion, captions — is exact (f64
//! tick math, core time-map integration for retimed clips).

use vicut_core::{CaptionCue, Clip, MediaTime, Project, TrackKind, resolve_motion};

use crate::media::DesktopAsset;
use crate::timeline_state::{active_clips, all_tracks};

/// Whether a preview layer can actually paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerStatus {
    /// Source file known in the session bin.
    Ready,
    /// `assetId` with no matching session asset (needs relink/import).
    Missing,
    /// Hand-made clip with no asset (title card / gap filler).
    Unattached,
}

/// One paintable video layer at the composed playhead, bottom → top.
#[derive(Clone, Debug)]
pub struct PreviewLayer {
    pub clip_id: String,
    pub clip_name: String,
    /// 0 = bottom (main); higher paints later (on top).
    pub order: usize,
    pub status: LayerStatus,
    /// Source file the renderer will decode (present when ready).
    pub path: Option<std::path::PathBuf>,
    /// Effective opacity at the playhead: evaluated motion opacity
    /// (keyframes over transform base) × fade envelope.
    pub opacity: f32,
    /// Source-media timestamp for this frame, in ticks.
    pub source_ticks: i64,
    /// Fractional source window `[x, y, w, h]` the painter may reveal
    /// (wipe transitions); `None` paints the whole frame.
    pub reveal: Option<[f32; 4]>,
    /// Canvas-fraction translate applied before painting (slide
    /// transitions); `[0, 0]` is unshifted.
    pub offset: [f32; 2],
    /// Clip color grade (Exposure/Brightness/Contrast/Saturation/
    /// Temperature effects folded into one value).
    pub grade: vicut_core::ColorGrade,
}

/// One active text clip at the playhead. Text paints as a native GPUI
/// overlay in the monitor (crisp fonts); export renders the same style
/// through FFmpeg `drawtext`, so both share this one source of truth.
#[derive(Clone, Debug)]
pub struct PreviewText {
    pub clip_id: String,
    pub style: vicut_core::TextStyle,
    /// Evaluated motion opacity × fade envelope at the playhead.
    pub opacity: f32,
}

/// One composed preview frame: layers plus live captions.
#[derive(Clone, Debug)]
pub struct PreviewFrame {
    pub at_ticks: i64,
    pub timecode: String,
    pub layers: Vec<PreviewLayer>,
    /// Active text clips (painted over the monitor, never decoded).
    pub texts: Vec<PreviewText>,
    pub captions: Vec<String>,
    /// Adjustment grades covering the playhead (count; `grade` is the
    /// folded value the pixel pipeline applies after compositing).
    pub grade_count: usize,
    /// Folded adjustment grade (identity when no adjustment covers).
    pub grade: vicut_core::ColorGrade,
    /// Clip asset ids with no session asset (relink hint for the UI).
    pub missing_assets: Vec<String>,
}

/// Fade-envelope gain at `at`: linear ramp over `fade_in` at the head and
/// `fade_out` at the tail (both relative to clip start), clamped to
/// `0.0..=1.0`. Mirrors export's ffmpeg `fade` filters so preview fades
/// match the rendered MP4.
fn fade_factor(clip: &Clip, at: MediaTime) -> f32 {
    let rel = at.as_ticks() - clip.start.as_ticks();
    let mut factor = 1.0f32;
    let fade_in = clip.fade_in.as_ticks();
    if fade_in > 0 && rel < fade_in {
        factor = factor.min(rel.max(0) as f32 / fade_in as f32);
    }
    let fade_out = clip.fade_out.as_ticks();
    if fade_out > 0 {
        let remaining = clip.duration.as_ticks() - rel;
        if remaining < fade_out {
            factor = factor.min(remaining.max(0) as f32 / fade_out as f32);
        }
    }
    factor.clamp(0.0, 1.0)
}

fn asset_by_id<'a>(assets: &'a [DesktopAsset], id: &str) -> Option<&'a DesktopAsset> {
    assets.iter().find(|a| a.id == id)
}

/// Compose the preview frame at `at`.
///
/// `assets` is the session bin; unknown ids report as missing (never as
/// ready, never silently dropped).
#[must_use]
pub fn compose_preview(project: &Project, assets: &[DesktopAsset], at: MediaTime) -> PreviewFrame {
    // Paint order: main (0), then overlays in array order.
    let mut order_of: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    order_of.insert(project.tracks.main.id.clone(), 0);
    for (index, track) in project.tracks.overlay.iter().enumerate() {
        order_of.insert(track.id.clone(), index + 1);
    }

    let mut layers = Vec::new();
    let mut texts: Vec<PreviewText> = Vec::new();
    let mut missing_assets = Vec::new();

    for (track, clip) in active_clips(project, at) {
        if track.kind == TrackKind::Audio {
            continue;
        }
        // Adjustment layers grade; they are not picture.
        if clip.adjustment.is_some() {
            continue;
        }
        // Text clips paint as monitor overlays (and as drawtext in
        // export); they never decode media.
        if let Some(style) = &clip.text {
            let motion = resolve_motion(clip.start, &clip.keyframes, &clip.transform, at);
            texts.push(PreviewText {
                clip_id: clip.id.clone(),
                style: style.clone(),
                opacity: (motion.opacity * fade_factor(clip, at)).clamp(0.0, 1.0),
            });
            continue;
        }
        let order = order_of.get(&track.id).copied().unwrap_or(usize::MAX);

        // Compound containers expand to absolute pseudo-clips; multicam
        // resolves to the active angle's media. Both mirror export.
        if let Some(compound) = &clip.compound {
            for expanded in vicut_core::expand_compound(clip.start, clip.duration, &compound.clips)
            {
                let abs_start = expanded.start.as_ticks();
                let abs_end = abs_start + expanded.duration.as_ticks();
                if at.as_ticks() < abs_start || at.as_ticks() >= abs_end {
                    continue;
                }
                layers.push(layer_for(
                    &expanded.id,
                    &expanded.name,
                    order,
                    expanded.asset_id.as_deref(),
                    1.0,
                    expanded.source_in.as_ticks()
                        + ((at.as_ticks() - abs_start) as f64 * expanded.speed as f64).round()
                            as i64,
                    vicut_core::ColorGrade::default(),
                    assets,
                    &mut missing_assets,
                ));
            }
            continue;
        }

        let (asset_id, source_ticks) = if let Some(multicam) = &clip.multicam {
            match vicut_core::resolve_multicam_source(multicam) {
                Some(angle) => (
                    angle.asset_id.clone(),
                    angle.source_in.as_ticks()
                        + ((at.as_ticks() - clip.start.as_ticks()) as f64 * clip.speed as f64)
                            .round() as i64,
                ),
                None => (None, clip.source_in.as_ticks()),
            }
        } else if clip.time_map != vicut_core::ClipTimeMap::default() {
            // Retimed clip: route through core's time-map integration
            // (speed keys / remap / freeze / reverse) instead of plain
            // `rel * speed`, matching export's `source_offset_for`.
            let rel = at.as_ticks() - clip.start.as_ticks();
            let offset =
                vicut_core::source_offset_for(clip.speed, clip.duration, Some(&clip.time_map), rel);
            (
                clip.asset_id.clone(),
                clip.source_in.as_ticks() + offset.round() as i64,
            )
        } else {
            (
                clip.asset_id.clone(),
                clip.source_in.as_ticks()
                    + ((at.as_ticks() - clip.start.as_ticks()) as f64 * clip.speed as f64).round()
                        as i64,
            )
        };

        let motion = resolve_motion(clip.start, &clip.keyframes, &clip.transform, at);
        // Effective opacity = evaluated motion opacity × fade envelope,
        // matching export (ffmpeg fade filters multiply the layer alpha).
        let opacity = motion.opacity * fade_factor(clip, at);
        layers.push(layer_for(
            &clip.id,
            &clip.name,
            order,
            asset_id.as_deref(),
            opacity,
            source_ticks,
            vicut_core::ColorGrade::from_effects(&clip.effects),
            assets,
            &mut missing_assets,
        ));
    }

    // Transition mixing: scale opacity and set wipe/slide geometry on both
    // neighbours. The centered window straddles the cut, so one side often
    // sits outside its clip range — synthesize that layer from the
    // neighbour's media at the extrapolated source time (the same handles
    // export extends segments into). Zoom/Blur have no geometry in the
    // media compositor and ride the crossfade opacity only.
    for track in all_tracks(project)
        .iter()
        .filter(|t| t.kind != TrackKind::Audio && !t.muted && t.visible)
    {
        let Some(resolved) = vicut_core::resolve_transition_at(track, &project.transitions, at)
        else {
            continue;
        };
        let progress = resolved.progress;
        let direction = vicut_core::transition_direction_of(&resolved.transition);
        let order = order_of.get(&track.id).copied().unwrap_or(usize::MAX);
        for (neighbour, role) in [
            (resolved.left.clone(), vicut_core::TransitionRole::Outgoing),
            (resolved.right.clone(), vicut_core::TransitionRole::Incoming),
        ] {
            let Some(clip) = neighbour else {
                continue;
            };
            let mix = vicut_core::transition_opacity(
                resolved.transition.kind,
                progress,
                role,
                resolved.kind,
            );
            let mut apply_geometry = |layer: &mut PreviewLayer| {
                if resolved.kind == vicut_core::TransitionPlacementKind::Cross {
                    match resolved.transition.kind {
                        vicut_core::TransitionType::Wipe
                            if role == vicut_core::TransitionRole::Incoming =>
                        {
                            layer.reveal =
                                Some(vicut_core::transition_wipe_rect(progress, direction).into());
                        }
                        vicut_core::TransitionType::Slide => {
                            layer.offset =
                                vicut_core::transition_slide_offset(progress, direction, role)
                                    .into();
                        }
                        _ => {}
                    }
                }
            };
            if let Some(layer) = layers.iter_mut().find(|layer| layer.clip_id == clip.id) {
                layer.opacity *= mix;
                apply_geometry(layer);
                continue;
            }
            if resolved.kind != vicut_core::TransitionPlacementKind::Cross {
                continue;
            }
            // Pre/post-roll half of the window: synthesize the layer.
            let (asset_id, source_ticks) = if let Some(multicam) = &clip.multicam {
                match vicut_core::resolve_multicam_source(multicam) {
                    Some(angle) => (
                        angle.asset_id.clone(),
                        angle.source_in.as_ticks()
                            + ((at.as_ticks() - clip.start.as_ticks()) as f64 * clip.speed as f64)
                                .round() as i64,
                    ),
                    None => (None, clip.source_in.as_ticks()),
                }
            } else {
                (
                    clip.asset_id.clone(),
                    clip.source_in.as_ticks()
                        + ((at.as_ticks() - clip.start.as_ticks()) as f64 * clip.speed as f64)
                            .round() as i64,
                )
            };
            let mut layer = layer_for(
                &clip.id,
                &clip.name,
                order,
                asset_id.as_deref(),
                mix,
                source_ticks,
                vicut_core::ColorGrade::from_effects(&clip.effects),
                assets,
                &mut missing_assets,
            );
            apply_geometry(&mut layer);
            layers.push(layer);
        }
    }

    layers.sort_by(|a, b| {
        a.order
            .cmp(&b.order)
            .then_with(|| a.clip_id.cmp(&b.clip_id))
    });

    let captions: Vec<String> = vicut_core::cues_at(&project.captions, at)
        .iter()
        .map(|c: &&CaptionCue| c.text.clone())
        .collect();

    // Grades covering the playhead (video lanes only, visible + unmuted):
    // counted, and folded field-wise (later adjustments override only the
    // fields they actually set, so one adjustment clip's identity fields
    // never erase another's grade).
    let mut grade_count = 0;
    let mut grade = vicut_core::ColorGrade::default();
    for adjustment_clip in all_tracks(project)
        .iter()
        .filter(|t| t.kind != TrackKind::Audio && !t.muted && t.visible)
        .flat_map(|t| t.clips.iter())
        .filter(|c| {
            c.adjustment.is_some()
                && at.as_ticks() >= c.start.as_ticks()
                && at.as_ticks() < c.end().as_ticks()
        })
    {
        grade_count += 1;
        let Some(adjustment) = &adjustment_clip.adjustment else {
            continue;
        };
        let folded = vicut_core::ColorGrade::from_effects(
            &vicut_core::adjustment_effective_effects(adjustment),
        );
        if folded.exposure != 0.0 {
            grade.exposure = folded.exposure;
        }
        if folded.brightness != 1.0 {
            grade.brightness = folded.brightness;
        }
        if folded.contrast != 1.0 {
            grade.contrast = folded.contrast;
        }
        if folded.saturation != 1.0 {
            grade.saturation = folded.saturation;
        }
        if folded.temperature != 0.0 {
            grade.temperature = folded.temperature;
        }
    }

    missing_assets.sort();
    missing_assets.dedup();

    PreviewFrame {
        at_ticks: at.as_ticks(),
        timecode: project.fps.timecode(at),
        layers,
        texts,
        captions,
        grade_count,
        grade,
        missing_assets,
    }
}

#[allow(clippy::too_many_arguments)]
fn layer_for(
    clip_id: &str,
    clip_name: &str,
    order: usize,
    asset_id: Option<&str>,
    opacity: f32,
    source_ticks: i64,
    grade: vicut_core::ColorGrade,
    assets: &[DesktopAsset],
    missing_assets: &mut Vec<String>,
) -> PreviewLayer {
    let (status, path, source_ticks) = match asset_id {
        None => (LayerStatus::Unattached, None, source_ticks),
        Some(id) => match asset_by_id(assets, id) {
            // A persisted asset whose file is gone reports Missing (the
            // Browser panel offers relink); export refuses it loudly.
            Some(asset) if asset.missing => {
                missing_assets.push(id.to_string());
                (LayerStatus::Missing, None, source_ticks)
            }
            Some(asset) => {
                // Clamp past-EOF seeks into range: ffmpeg -ss past the end
                // fails the decode, which would blank the monitor.
                let clamped = if asset.duration_ticks > 0 {
                    source_ticks.clamp(0, asset.duration_ticks - 1)
                } else {
                    source_ticks
                };
                (LayerStatus::Ready, Some(asset.path.clone()), clamped)
            }
            None => {
                missing_assets.push(id.to_string());
                (LayerStatus::Missing, None, source_ticks)
            }
        },
    };
    PreviewLayer {
        clip_id: clip_id.to_string(),
        clip_name: clip_name.to_string(),
        order,
        status,
        path,
        opacity,
        source_ticks,
        reveal: None,
        offset: [0.0, 0.0],
        grade,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_core::{Clip, ClipTimeMap, ClipTransform, FrameRate};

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
            asset_id: None,
            keyframes: Vec::new(),
            effects: Vec::new(),
            transform: ClipTransform::default(),
            time_map: ClipTimeMap::default(),
            text: None,
            compound: None,
            adjustment: None,
            tracking: None,
            multicam: None,
        }
    }

    fn demo_project() -> Project {
        let mut project = Project::new("proj_1", "Demo", 1920, 1080, FrameRate::fps30(), "main")
            .expect("project");
        let mut clip = leaf_clip("a", "main", 0, 120_000);
        clip.asset_id = Some("asset_1".to_string());
        project.tracks.main.add_clip(clip).expect("clip");
        project.captions.push(
            CaptionCue::new(
                "cue_1",
                MediaTime::ZERO,
                MediaTime::from_ticks(60_000),
                "Hi",
            )
            .expect("cue"),
        );
        project
    }

    #[test]
    fn composes_layers_and_captions() {
        let project = demo_project();
        let assets = vec![DesktopAsset {
            id: "asset_1".to_string(),
            name: "a.mp4".to_string(),
            kind: crate::media::MediaKind::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 10,
            path: std::path::PathBuf::from("a.mp4"),
            duration_ticks: 0,
            width: None,
            height: None,
            fps_num: None,
            fps_den: None,
            has_video: false,
            has_audio: false,
            thumbnail: None,
            waveform: None,
            missing: false,
        }];
        let frame = compose_preview(&project, &assets, MediaTime::from_ticks(10_000));
        assert_eq!(frame.layers.len(), 1);
        assert_eq!(frame.layers[0].status, LayerStatus::Ready);
        assert_eq!(frame.captions, vec!["Hi".to_string()]);
        assert_eq!(frame.timecode, "00:00:00:02");
    }

    #[test]
    fn fade_envelope_scales_layer_opacity() {
        let mut project =
            Project::new("p", "Fades", 320, 240, FrameRate::fps30(), "main").expect("project");
        let mut clip = leaf_clip("a", "main", 0, 120_000);
        clip.asset_id = Some("asset_1".to_string());
        clip.fade_in = MediaTime::from_ticks(60_000);
        clip.fade_out = MediaTime::from_ticks(60_000);
        project.tracks.main.add_clip(clip).expect("clip");
        let assets = vec![DesktopAsset {
            id: "asset_1".to_string(),
            name: "a.mp4".to_string(),
            kind: crate::media::MediaKind::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 10,
            path: std::path::PathBuf::from("a.mp4"),
            duration_ticks: 0,
            width: None,
            height: None,
            fps_num: None,
            fps_den: None,
            has_video: false,
            has_audio: false,
            thumbnail: None,
            waveform: None,
            missing: false,
        }];
        // Head of the fade-in (1/4 through): 0.25 gain.
        let frame = compose_preview(&project, &assets, MediaTime::from_ticks(15_000));
        assert!((frame.layers[0].opacity - 0.25).abs() < f32::EPSILON);
        // Middle: full gain.
        let frame = compose_preview(&project, &assets, MediaTime::from_ticks(60_000));
        assert!((frame.layers[0].opacity - 1.0).abs() < f32::EPSILON);
        // 3/4 through the fade-out: remaining 15_000 of 60_000 => 0.25 gain.
        let frame = compose_preview(&project, &assets, MediaTime::from_ticks(105_000));
        assert!((frame.layers[0].opacity - 0.25).abs() < f32::EPSILON);
    }

    fn session_asset() -> Vec<DesktopAsset> {
        vec![DesktopAsset {
            id: "asset_1".to_string(),
            name: "a.mp4".to_string(),
            kind: crate::media::MediaKind::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 10,
            path: std::path::PathBuf::from("a.mp4"),
            duration_ticks: 0,
            width: None,
            height: None,
            fps_num: None,
            fps_den: None,
            has_video: false,
            has_audio: false,
            thumbnail: None,
            waveform: None,
            missing: false,
        }]
    }

    fn two_clip_project(kind: vicut_core::TransitionType) -> Project {
        let mut project =
            Project::new("p", "Trans", 320, 240, FrameRate::fps30(), "main").expect("project");
        let mut a = leaf_clip("a", "main", 0, 60_000);
        a.asset_id = Some("asset_1".to_string());
        let mut b = leaf_clip("b", "main", 60_000, 60_000);
        b.asset_id = Some("asset_1".to_string());
        project.tracks.main.add_clip(a).expect("clip a");
        project.tracks.main.add_clip(b).expect("clip b");
        project.transitions.push(vicut_core::ClipTransition {
            id: "t1".to_string(),
            track_id: "main".to_string(),
            at: MediaTime::from_ticks(60_000),
            duration: MediaTime::from_ticks(12_000),
            kind,
            direction: Some(vicut_core::TransitionDirection::Left),
        });
        project
    }

    #[test]
    fn text_clips_become_texts_not_layers() {
        let mut project = demo_project();
        let mut title = leaf_clip("title", "main", 0, 120_000);
        title.text = Some(vicut_core::lower_third_preset("Hello VICUT"));
        project.tracks.main.clips.push(title);
        let frame = compose_preview(&project, &session_asset(), MediaTime::from_ticks(10_000));
        assert_eq!(frame.layers.len(), 1, "only the media clip is a layer");
        assert_eq!(frame.texts.len(), 1);
        assert_eq!(frame.texts[0].style.text, "Hello VICUT");
        assert!((frame.texts[0].opacity - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn dissolve_mixes_both_neighbours_at_window_midpoint() {
        let project = two_clip_project(vicut_core::TransitionType::CrossDissolve);
        // Window is [54_000, 66_000): at the cut, progress is exactly 0.5
        // and clip a must be synthesized from its post-roll handle.
        let frame = compose_preview(&project, &session_asset(), MediaTime::from_ticks(60_000));
        assert_eq!(frame.layers.len(), 2);
        for layer in &frame.layers {
            assert!(
                (layer.opacity - 0.5).abs() < 1e-4,
                "clip {} opacity {} should be ~0.5",
                layer.clip_id,
                layer.opacity
            );
        }
    }

    #[test]
    fn wipe_reveals_the_incoming_clip_only() {
        let project = two_clip_project(vicut_core::TransitionType::Wipe);
        let frame = compose_preview(&project, &session_asset(), MediaTime::from_ticks(60_000));
        let incoming = frame
            .layers
            .iter()
            .find(|l| l.clip_id == "b")
            .expect("incoming");
        assert_eq!(incoming.reveal, Some([0.0, 0.0, 0.5, 1.0]));
        assert!((incoming.opacity - 1.0).abs() < f32::EPSILON);
        let outgoing = frame
            .layers
            .iter()
            .find(|l| l.clip_id == "a")
            .expect("outgoing");
        assert_eq!(outgoing.reveal, None);
    }

    #[test]
    fn reports_missing_assets() {
        let project = demo_project();
        let frame = compose_preview(&project, &[], MediaTime::from_ticks(10_000));
        assert_eq!(frame.layers[0].status, LayerStatus::Missing);
        assert_eq!(frame.missing_assets, vec!["asset_1".to_string()]);
        // Past the clip end: no layers, no captions.
        let frame = compose_preview(&project, &[], MediaTime::from_ticks(200_000));
        assert!(frame.layers.is_empty());
        assert!(frame.captions.is_empty());
    }
}
