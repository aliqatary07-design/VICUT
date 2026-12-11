use crate::load_project;
use crate::render::{build_render_plan, render_plan_to_edl};
use anyhow::{Context, Result};
use std::path::Path;

pub fn edl(file: &Path, output: Option<&Path>) -> Result<()> {
    let loaded = load_project(file)?;
    let project = &loaded.project;

    let plan = build_render_plan(project);
    let edl = render_plan_to_edl(&plan);

    if let Some(output_path) = output {
        std::fs::write(output_path, edl)
            .with_context(|| format!("failed to write EDL to {}", output_path.display()))?;
        println!("EDL written to {}", output_path.display());
    } else {
        println!("{}", edl);
    }
    Ok(())
}
