use anyhow::{Result, Context};
use std::path::Path;
use vicut_core::Project;
use crate::{load_project, render_plan::build_render_plan, render_plan::render_plan_to_json, render_plan::hash_render_plan};

pub fn render_plan(file: &Path, output: Option<&Path>, format: &str) -> Result<()> {
    let loaded = load_project(file)?;
    let project = &loaded.project;

    let plan = build_render_plan(project);

    match format {
        "json" => {
            let json = render_plan_to_json(&plan);
            if let Some(output_path) = output {
                std::fs::write(output_path, json)
                    .with_context(|| format!("failed to write render plan to {}", output_path.display()))?;
                println!("Render plan written to {}", output_path.display());
            } else {
                println!("{}", json);
            }
        }
        "text" => {
            let edl = crate::render_plan::render_plan_to_edl(&plan);
            if let Some(output_path) = output {
                std::fs::write(output_path, edl)
                    .with_context(|| format!("failed to write EDL to {}", output_path.display()))?;
                println!("EDL written to {}", output_path.display());
            } else {
                println!("{}", edl);
            }
        }
        "hash" => {
            let hash = hash_render_plan(&plan);
            if let Some(output_path) = output {
                std::fs::write(output_path, hash)
                    .with_context(|| format!("failed to write hash to {}", output_path.display()))?;
            } else {
                println!("{}", hash);
            }
        }
        _ => {
            anyhow::bail!("unknown format: {} (expected json, text, or hash)", format);
        }
    }
    Ok(())
}