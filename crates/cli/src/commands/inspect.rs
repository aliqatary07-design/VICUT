use crate::load_project;
use anyhow::Result;
use std::path::Path;
use vicut_core::Project;

pub fn inspect(file: &Path, format: &str) -> Result<()> {
    let loaded = load_project(file)?;
    let project = &loaded.project;

    match format {
        "json" => {
            let output = serde_json::json!({
                "project": project_summary(project),
                "tracks": tracks_summary(project),
                "clips": clips_summary(project),
                "captions": project.captions.iter().map(|c| serde_json::json!({
                    "id": c.id,
                    "start": c.start.as_ticks(),
                    "end": c.end.as_ticks(),
                    "text": c.text,
                    "durationSec": (c.end.as_ticks() - c.start.as_ticks()) as f64 / 120000.0,
                })).collect::<Vec<_>>(),
                "markers": project.markers.iter().map(|m| serde_json::json!({
                    "id": m.id,
                    "time": m.time.as_ticks(),
                    "name": m.name,
                    "timeSec": m.time.as_seconds(),
                })).collect::<Vec<_>>(),
                "transitions": project.transitions.iter().map(|t| serde_json::json!({
                    "id": t.id,
                    "trackId": t.track_id,
                    "at": t.at.as_ticks(),
                    "duration": t.duration.as_ticks(),
                    "kind": format!("{:?}", t.kind),
                })).collect::<Vec<_>>(),
            });
            println!("{}", serde_json::to_string_pretty(&output)?);
        }
        _ => {
            print_project_summary(project);
            print_tracks_summary(project);
            print_clips_summary(project);
        }
    }
    Ok(())
}

fn project_summary(project: &Project) -> serde_json::Value {
    serde_json::json!({
        "id": project.id,
        "name": project.name,
        "width": project.width,
        "height": project.height,
        "fps": {
            "numerator": project.fps.numerator,
            "denominator": project.fps.denominator,
            "fps": project.fps.as_f64(),
        },
        "durationTicks": project.duration().as_ticks(),
        "durationSec": project.duration().as_seconds(),
        "background": project.background.as_ref().map(|b| match b {
            vicut_core::Background::Color(c) => serde_json::json!({ "kind": "color", "color": c }),
            vicut_core::Background::Gradient { from, to, angle } => serde_json::json!({ "kind": "gradient", "from": from, "to": to, "angle": angle }),
        }),
        "captionStyle": project.caption_style.is_some(),
        "counts": {
            "overlayTracks": project.tracks.overlay.len(),
            "audioTracks": project.tracks.audio.len(),
            "totalClips": project.tracks.overlay.iter().map(|t| t.clips.len()).sum::<usize>()
                + project.tracks.main.clips.len()
                + project.tracks.audio.iter().map(|t| t.clips.len()).sum::<usize>(),
            "captions": project.captions.len(),
            "markers": project.markers.len(),
            "transitions": project.transitions.len(),
        },
    })
}

fn tracks_summary(project: &Project) -> serde_json::Value {
    let mut tracks = Vec::new();
    tracks.push(track_summary(&project.tracks.main, 0));
    for (i, track) in project.tracks.overlay.iter().enumerate() {
        tracks.push(track_summary(track, i + 1));
    }
    for (i, track) in project.tracks.audio.iter().enumerate() {
        tracks.push(track_summary(track, project.tracks.overlay.len() + 1 + i));
    }
    serde_json::Value::Array(tracks)
}

fn track_summary(track: &vicut_core::Track, order: usize) -> serde_json::Value {
    serde_json::json!({
        "id": track.id,
        "kind": format!("{:?}", track.kind).to_lowercase(),
        "name": track.name,
        "order": order,
        "muted": track.muted,
        "locked": track.locked,
        "visible": track.visible,
        "solo": track.solo,
        "clipCount": track.clips.len(),
        "durationTicks": track.duration().as_ticks(),
        "durationSec": track.duration().as_seconds(),
    })
}

fn clips_summary(project: &Project) -> serde_json::Value {
    let mut clips = Vec::new();
    for clip in &project.tracks.main.clips {
        clips.push(clip_summary(clip, "main"));
    }
    for track in &project.tracks.overlay {
        for clip in &track.clips {
            clips.push(clip_summary(clip, &track.id));
        }
    }
    for track in &project.tracks.audio {
        for clip in &track.clips {
            clips.push(clip_summary(clip, &track.id));
        }
    }
    serde_json::Value::Array(clips)
}

fn clip_summary(clip: &vicut_core::Clip, track_id: &str) -> serde_json::Value {
    serde_json::json!({
        "id": clip.id,
        "trackId": track_id,
        "name": clip.name,
        "startTicks": clip.start.as_ticks(),
        "endTicks": clip.end().as_ticks(),
        "durationTicks": clip.duration.as_ticks(),
        "startSec": clip.start.as_seconds(),
        "endSec": clip.end().as_seconds(),
        "durationSec": clip.duration.as_seconds(),
        "sourceInTicks": clip.source_in.as_ticks(),
        "sourceOutTicks": (clip.source_in.as_ticks() as f64 + clip.duration.as_ticks() as f64 * clip.speed as f64).round() as i64,
        "speed": clip.speed,
        "volume": clip.volume,
        "fadeInTicks": clip.fade_in.as_ticks(),
        "fadeOutTicks": clip.fade_out.as_ticks(),
        "assetId": clip.asset_id,
        "hasKeyframes": !clip.keyframes.is_empty(),
        "keyframeCount": clip.keyframes.len(),
        "hasEffects": !clip.effects.is_empty(),
        "effectCount": clip.effects.len(),
        "hasTransform": clip.transform != vicut_core::ClipTransform::default(),
        "hasTimeMap": clip.time_map != vicut_core::ClipTimeMap::default(),
        "hasText": clip.text.is_some(),
        "isCompound": clip.compound.is_some(),
        "isAdjustment": clip.adjustment.is_some(),
        "hasTracking": clip.tracking.is_some(),
        "isMulticam": clip.multicam.is_some(),
    })
}

fn print_project_summary(project: &Project) {
    println!("═══ Project ═══");
    println!("  Name:        {}", project.name);
    println!("  ID:          {}", project.id);
    println!("  Canvas:      {}x{}", project.width, project.height);
    println!(
        "  Frame Rate:  {}/{} ({:.3} fps)",
        project.fps.numerator,
        project.fps.denominator,
        project.fps.as_f64()
    );
    println!(
        "  Duration:    {:.3}s ({} ticks)",
        project.duration().as_seconds(),
        project.duration().as_ticks()
    );
    match &project.background {
        Some(vicut_core::Background::Color(c)) => println!("  Background:  color {}", c),
        Some(vicut_core::Background::Gradient { from, to, angle }) => {
            println!("  Background:  gradient {}→{} @{}°", from, to, angle)
        }
        None => println!("  Background:  default"),
    }
    println!(
        "  Caption Style: {}",
        if project.caption_style.is_some() {
            "custom"
        } else {
            "default"
        }
    );
    println!();
}

fn print_tracks_summary(project: &Project) {
    println!("═══ Tracks ═══");
    print_track_summary(&project.tracks.main, 0, "main");
    for (i, track) in project.tracks.overlay.iter().enumerate() {
        print_track_summary(track, i + 1, "overlay");
    }
    for (i, track) in project.tracks.audio.iter().enumerate() {
        print_track_summary(track, project.tracks.overlay.len() + 1 + i, "audio");
    }
    println!();
}

fn print_track_summary(track: &vicut_core::Track, order: usize, kind: &str) {
    let flags = [
        if track.muted { "muted" } else { "" },
        if track.locked { "locked" } else { "" },
        if !track.visible { "hidden" } else { "" },
        if track.solo { "solo" } else { "" },
    ]
    .iter()
    .filter(|s| !s.is_empty())
    .map(|s| *s)
    .collect::<Vec<_>>()
    .join(", ");
    let flags_str = if flags.is_empty() {
        String::new()
    } else {
        format!("[{flags}]")
    };
    println!(
        "  [{}] {} ({}) — {} clips, {:.3}s {}",
        order,
        track.name,
        kind,
        track.clips.len(),
        track.duration().as_seconds(),
        flags_str
    );
}

fn print_clip_summary(clip: &vicut_core::Clip, track_id: &str) {
    let asset = clip.asset_id.as_deref().unwrap_or("(no asset)");
    println!(
        "  {} \"{}\" [{}] {:.3}s→{:.3}s ({:.3}s) src+{:.3}s @{}x asset {}",
        clip.id,
        clip.name,
        track_id,
        clip.start.as_seconds(),
        clip.end().as_seconds(),
        clip.duration.as_seconds(),
        clip.source_in.as_seconds(),
        clip.speed,
        asset,
    );
}

fn print_clips_summary(project: &Project) {
    println!("═══ Clips ═══");
    for clip in &project.tracks.main.clips {
        print_clip_summary(clip, "main");
    }
    for track in &project.tracks.overlay {
        for clip in &track.clips {
            print_clip_summary(clip, &track.id);
        }
    }
    for track in &project.tracks.audio {
        for clip in &track.clips {
            print_clip_summary(clip, &track.id);
        }
    }
    if project.captions.is_empty() && project.markers.is_empty() && project.transitions.is_empty() {
        return;
    }
    println!();
    if !project.captions.is_empty() {
        println!("═══ Captions ═══");
        for c in &project.captions {
            println!(
                "  {} [{:.3}s → {:.3}s] \"{}\"",
                c.id,
                c.start.as_seconds(),
                c.end.as_seconds(),
                c.text
            );
        }
        println!();
    }
    if !project.markers.is_empty() {
        println!("═══ Markers ═══");
        for m in &project.markers {
            println!("  {} @ {:.3}s — {}", m.id, m.time.as_seconds(), m.name);
        }
        println!();
    }
    if !project.transitions.is_empty() {
        println!("═══ Transitions ═══");
        for t in &project.transitions {
            println!(
                "  {} @ {:.3}s ({:.3}s) {:?} on {}",
                t.id,
                t.at.as_seconds(),
                t.duration.as_seconds(),
                t.kind,
                t.track_id
            );
        }
    }
}
