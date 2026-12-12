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
    pub track_id: String,
    /// 0 = bottom (main); higher paints later (on top).
    pub order: usize,
    /// Compound provenance (`None` = top-level clip).
    pub compound_id: Option<String>,
    pub compound_name: Option<String>,
    /// Resolved source asset (multicam resolves through the active angle).
    pub asset_id: Option<String>,
    pub status: LayerStatus,
    /// Source file the renderer will decode (present when ready).
    pub path: Option<std::path::PathBuf>,
    /// Effective opacity at the playhead: evaluated motion opacity
    /// (keyframes over transform base) × fade envelope.
    pub opacity: f32,
    /// Source-media timestamp for this frame, in ticks.
    pub source_ticks: i64,
    pub label: String,
}

/// One composed preview frame: layers plus live captions.
#[derive(Clone, Debug)]
pub struct PreviewFrame {
    pub at_ticks: i64,
    pub timecode: String,
    pub layers: Vec<PreviewLayer>,
    pub captions: Vec<String>,
    /// Adjustment grades covering the playhead (count only; the pixel
    /// pipeline applies them later).
    pub grade_count: usize,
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
    let mut missing_assets = Vec::new();

    for (track, clip) in active_clips(project, at) {
        if track.kind == TrackKind::Audio {
            continue;
        }
        // Adjustment layers grade; they are not picture.
        if clip.adjustment.is_some() {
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
                    &track.id,
                    order,
                    Some((clip.id.clone(), clip.name.clone())),
                    expanded.asset_id.as_deref(),
                    1.0,
                    expanded.source_in.as_ticks()
                        + ((at.as_ticks() - abs_start) as f64 * expanded.speed as f64).round()
                            as i64,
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
            &track.id,
            order,
            None,
            asset_id.as_deref(),
            opacity,
            source_ticks,
            assets,
            &mut missing_assets,
        ));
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

    // Grades covering the playhead (video lanes only, visible + unmuted).
    let grade_count = all_tracks(project)
        .iter()
        .filter(|t| t.kind != TrackKind::Audio && !t.muted && t.visible)
        .flat_map(|t| t.clips.iter())
        .filter(|c| {
            c.adjustment.is_some()
                && at.as_ticks() >= c.start.as_ticks()
                && at.as_ticks() < c.end().as_ticks()
        })
        .count();

    missing_assets.sort();
    missing_assets.dedup();

    PreviewFrame {
        at_ticks: at.as_ticks(),
        timecode: project.fps.timecode(at),
        layers,
        captions,
        grade_count,
        missing_assets,
    }
}

#[allow(clippy::too_many_arguments)]
fn layer_for(
    clip_id: &str,
    clip_name: &str,
    track_id: &str,
    order: usize,
    compound: Option<(String, String)>,
    asset_id: Option<&str>,
    opacity: f32,
    source_ticks: i64,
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
        track_id: track_id.to_string(),
        order,
        compound_id: compound.as_ref().map(|(id, _)| id.clone()),
        compound_name: compound.as_ref().map(|(_, name)| name.clone()),
        asset_id: asset_id.map(str::to_string),
        status,
        path,
        opacity,
        source_ticks,
        label: format!("{clip_name} @ {order}"),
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
