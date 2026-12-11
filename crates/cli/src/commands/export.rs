//! Real MP4 export: translate the loaded project into a
//! `vicut_media::ExportSpec` (asset ids are file paths relative to the
//! project file's directory) and drive ffmpeg through `vicut-media`.
//! `--plan-only` keeps the old sidecar behaviour (render plan JSON + EDL)
//! for debugging without encoding.

use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use vicut_core::{Clip, Project};

use crate::load_project;
use crate::render::{build_render_plan, render_plan_to_edl, render_plan_to_json};

pub fn export(
    file: &Path,
    output: PathBuf,
    codec: String,
    resolution: String,
    fps: Option<u32>,
    bitrate: Option<u32>,
    audio_codec: String,
    audio_bitrate: u32,
    plan_only: bool,
) -> Result<()> {
    let loaded = load_project(file)?;
    let project = &loaded.project;
    let plan = build_render_plan(project);

    if plan.duration_ticks <= 0 {
        anyhow::bail!("cannot export an empty timeline");
    }

    let project_dir: PathBuf = file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    println!("Exporting project: {}", project.name);
    println!("  Duration: {:.3}s", plan.duration_ticks as f64 / 120_000.0);
    println!("  Segments: {}", plan.segments.len());
    println!("  Canvas: {}x{}", plan.width, plan.height);
    println!("  FPS: {}/{}", plan.fps.numerator, plan.fps.denominator);
    println!("  Output: {}", output.display());

    if plan_only {
        let plan_json = render_plan_to_json(&plan);
        let plan_path = output.with_extension("plan.json");
        std::fs::write(&plan_path, plan_json)
            .with_context(|| format!("failed to write render plan to {}", plan_path.display()))?;
        println!("  Render plan written to {}", plan_path.display());

        let edl = render_plan_to_edl(&plan);
        let edl_path = output.with_extension("edl");
        std::fs::write(&edl_path, edl)
            .with_context(|| format!("failed to write EDL to {}", edl_path.display()))?;
        println!("  EDL written to {}", edl_path.display());
        return Ok(());
    }

    if let Some(mbps) = bitrate {
        eprintln!(
            "warning: --bitrate {mbps} Mbps is not supported by the export engine \
             (quality is CRF-controlled); ignoring"
        );
    }

    let settings = build_settings(
        project,
        &codec,
        &resolution,
        fps,
        &audio_codec,
        audio_bitrate,
    )?;
    println!("  Video codec: {}", settings.video_codec);
    println!("  Audio codec: {}", settings.audio_codec);

    let spec = build_export_spec(project, &project_dir, output.clone(), settings)?;

    let bins = vicut_media::MediaBinaries::discover()
        .context("ffmpeg not found — install ffmpeg or set VICUT_FFMPEG")?;

    let cancel = AtomicBool::new(false);
    let mut last_pct: i32 = -1;
    vicut_media::run_export(&bins, &spec, &cancel, |p| {
        let pct = (p.fraction * 100.0) as i32;
        if pct != last_pct {
            last_pct = pct;
            let fps = p.fps.map(|f| f.round() as i64).unwrap_or(0);
            eprint!("\rExporting MP4… {pct}% ({fps} fps)");
            let _ = std::io::stderr().flush();
        }
    })
    .map_err(|e| anyhow::anyhow!("MP4 export failed: {e}"))?;
    eprintln!();
    println!("Exported MP4 to {}", output.display());
    Ok(())
}

fn build_settings(
    project: &Project,
    codec: &str,
    resolution: &str,
    fps: Option<u32>,
    audio_codec: &str,
    audio_bitrate: u32,
) -> Result<vicut_media::ExportSettings> {
    let (width, height) = parse_resolution(project, resolution)?;
    if width == 0 || height == 0 || width % 2 != 0 || height % 2 != 0 {
        anyhow::bail!("export canvas {width}x{height} must be positive and even-sized for MP4");
    }
    let (fps_num, fps_den) = match fps {
        Some(n) if n > 0 => (n, 1),
        Some(_) => anyhow::bail!("--fps must be positive"),
        None => (project.fps.numerator, project.fps.denominator.max(1)),
    };
    Ok(vicut_media::ExportSettings {
        width,
        height,
        fps_num,
        fps_den,
        video_codec: map_video_codec(codec)?,
        audio_codec: map_audio_codec(audio_codec),
        audio_bitrate_kbps: audio_bitrate,
        ..vicut_media::ExportSettings::default()
    })
}

fn parse_resolution(project: &Project, resolution: &str) -> Result<(u32, u32)> {
    match resolution.trim().to_lowercase().as_str() {
        "source" => Ok((project.width, project.height)),
        "1080p" => Ok((1920, 1080)),
        "720p" => Ok((1280, 720)),
        "4k" => Ok((3840, 2160)),
        other => {
            let (w, h) = other.split_once('x').with_context(|| {
                format!(
                    "invalid resolution: {resolution} (expected source, 1080p, 720p, 4k, or WxH)"
                )
            })?;
            let width: u32 = w
                .trim()
                .parse()
                .with_context(|| format!("invalid resolution width: {w}"))?;
            let height: u32 = h
                .trim()
                .parse()
                .with_context(|| format!("invalid resolution height: {h}"))?;
            Ok((width, height))
        }
    }
}

fn map_video_codec(codec: &str) -> Result<String> {
    match codec.trim().to_lowercase().as_str() {
        "h264" | "x264" | "libx264" => Ok("libx264".to_string()),
        "hevc" | "h265" | "x265" | "libx265" => Ok("libx265".to_string()),
        "vp9" | "libvpx-vp9" => Ok("libvpx-vp9".to_string()),
        "av1" | "libaom-av1" => Ok("libaom-av1".to_string()),
        other if other.starts_with("lib") => Ok(other.to_string()),
        other => anyhow::bail!("unknown video codec: {other} (expected h264, hevc, vp9, av1)"),
    }
}

fn map_audio_codec(codec: &str) -> String {
    match codec.trim().to_lowercase().as_str() {
        "aac" => "aac".to_string(),
        "opus" | "libopus" => "libopus".to_string(),
        "mp3" | "libmp3lame" => "libmp3lame".to_string(),
        other => other.to_string(),
    }
}

/// Translate a project into an export spec. Policy mirrors the desktop
/// adapter: muted/hidden video lanes and adjustment/text clips are skipped,
/// compound children are expanded (fades zeroed), multicam uses the active
/// angle, and an unresolvable asset id is a hard error (no silent drops).
/// Here asset ids are paths relative to the project file's directory.
fn build_export_spec(
    project: &Project,
    project_dir: &Path,
    output_path: PathBuf,
    settings: vicut_media::ExportSettings,
) -> Result<vicut_media::ExportSpec> {
    let total_duration_ticks = project.duration().as_ticks();
    if total_duration_ticks <= 0 {
        anyhow::bail!("cannot export an empty timeline");
    }
    let background_hex = match &project.background {
        Some(vicut_core::Background::Color(hex)) => hex.clone(),
        Some(vicut_core::Background::Gradient { from, .. }) => from.clone(),
        None => "000000".to_string(),
    };

    let resolve_path = |clip_id: &str, asset_id: &str| -> Result<PathBuf> {
        let raw = Path::new(asset_id);
        let resolved = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            project_dir.join(raw)
        };
        if resolved.exists() {
            Ok(resolved)
        } else {
            anyhow::bail!(
                "clip {clip_id} references missing media file {} (asset {asset_id}) — \
                 place the file beside the project file or use an absolute path",
                resolved.display()
            )
        }
    };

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
                    video_segments.push(vicut_media::ExportVideoSegment {
                        path: resolve_path(&clip.id, &asset_id)?,
                        timeline_start_ticks: expanded.start.as_ticks(),
                        duration_ticks: expanded.duration.as_ticks(),
                        source_in_ticks: expanded.source_in.as_ticks(),
                        speed: expanded.speed as f64,
                        opacity,
                        fade_in_ticks: 0,
                        fade_out_ticks: 0,
                        z_index: order as i32,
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
            video_segments.push(vicut_media::ExportVideoSegment {
                path: resolve_path(&clip.id, &asset_id)?,
                timeline_start_ticks: clip.start.as_ticks(),
                duration_ticks: clip.duration.as_ticks(),
                source_in_ticks: source_in.as_ticks(),
                speed: clip.speed as f64,
                opacity,
                fade_in_ticks: clip.fade_in.as_ticks(),
                fade_out_ticks: clip.fade_out.as_ticks(),
                z_index: order as i32,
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
                    audio_segments.push(vicut_media::ExportAudioSegment {
                        path: resolve_path(&clip.id, &asset_id)?,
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
            audio_segments.push(vicut_media::ExportAudioSegment {
                path: resolve_path(&clip.id, &asset_id)?,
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

    Ok(vicut_media::ExportSpec {
        total_duration_ticks,
        background_hex,
        settings,
        video_segments,
        audio_segments,
        output_path,
    })
}
