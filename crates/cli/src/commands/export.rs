use anyhow::{Result, Context};
use std::path::Path;
use vicut_core::Project;
use crate::{load_project, render_plan::build_render_plan};

pub fn export(
    file: &Path,
    output: Path,
    codec: String,
    resolution: String,
    fps: Option<u32>,
    bitrate: Option<u32>,
    audio_codec: String,
    audio_bitrate: u32,
) -> Result<()> {
    let loaded = load_project(file)?;
    let project = &loaded.project;

    let plan = build_render_plan(project);

    // Validate project has content
    if plan.segments.is_empty() && plan.captions.is_empty() {
        anyhow::bail!("project has no video segments or captions to render");
    }

    println!("Rendering project: {}", project.name);
    println!("  Duration: {:.3}s", plan.duration_ticks as f64 / 120000.0);
    println!("  Segments: {}", plan.segments.len());
    println!("  Canvas: {}x{}", plan.width, plan.height);
    println!("  FPS: {}/{}", plan.fps.numerator, plan.fps.denominator);
    println!("  Output: {}", output.display());
    println!("  Video codec: {}", codec);
    println!("  Audio codec: {}", audio_codec);

    // TODO: Implement actual rendering using FFmpeg
    // For now, this is a stub that generates the render plan and EDL
    // The actual media pipeline integration will be added next

    println!("\n⚠️  Export command is a stub - full FFmpeg integration coming next");
    println!("    Render plan and EDL would be used to drive the native media pipeline");

    // Generate render plan JSON as a side artifact
    let plan_json = crate::render_plan::render_plan_to_json(&plan);
    let plan_path = output.with_extension("plan.json");
    std::fs::write(&plan_path, plan_json)
        .with_context(|| format!("failed to write render plan to {}", plan_path.display()))?;
    println!("  Render plan written to {}", plan_path.display());

    // Generate EDL as a side artifact
    let edl = crate::render_plan::render_plan_to_edl(&plan);
    let edl_path = output.with_extension("edl");
    std::fs::write(&edl_path, edl)
        .with_context(|| format!("failed to write EDL to {}", edl_path.display()))?;
    println!("  EDL written to {}", edl_path.display());

    Ok(())
}