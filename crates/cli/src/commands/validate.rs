use anyhow::{Result, Context};
use std::path::Path;
use vicut_core::Project;
use crate::load_project;

pub fn validate(file: &Path, format: &str) -> Result<()> {
    let loaded = load_project(file)?;
    let project = &loaded.project;

    let errors = project.validate_all();

    match format {
        "json" => {
            let output = serde_json::json!({
                "valid": errors.is_empty(),
                "errors": errors.iter().map(|e| e.to_string()).collect::<Vec<_>>(),
            });
            println!("{}", serde_json::to_string_pretty(&output)?);
        }
        _ => {
            if errors.is_empty() {
                println!("✓ Project is valid");
                println!("  Name: {}", project.name);
                println!("  ID: {}", project.id);
                println!("  Canvas: {}x{} @ {}/{}fps", project.width, project.height, project.fps.numerator, project.fps.denominator);
                println!("  Duration: {:.3}s", project.duration().as_seconds());
                println!("  Tracks: {} overlay, 1 main, {} audio", project.tracks.overlay.len(), project.tracks.audio.len());
                let clip_count: usize = project.tracks.overlay.iter().map(|t| t.clips.len()).sum::<usize>()
                    + project.tracks.main.clips.len()
                    + project.tracks.audio.iter().map(|t| t.clips.len()).sum::<usize>();
                println!("  Clips: {}", clip_count);
                println!("  Captions: {}", project.captions.len());
                println!("  Markers: {}", project.markers.len());
                println!("  Transitions: {}", project.transitions.len());
            } else {
                eprintln!("✗ Project validation failed ({} error(s)):", errors.len());
                for (i, err) in errors.iter().enumerate() {
                    eprintln!("  {}. {}", i + 1, err);
                }
                std::process::exit(1);
            }
        }
    }
    Ok(())
}