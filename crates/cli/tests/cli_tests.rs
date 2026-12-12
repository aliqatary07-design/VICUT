//! Deterministic CLI tests for vicut-cli
//!
//! These tests verify the CLI commands produce consistent output
//! for known inputs, ensuring the headless automation layer is reliable.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use vicut_core::{Clip, ClipTimeMap, ClipTransform, FrameRate, MediaTime, Project, TrackKind};

/// Minimal std-only temp directory. Replaces the `tempfile` dev-dependency,
/// whose `getrandom`/`windows-sys` chain requires MinGW `dlltool.exe` to link
/// test binaries on Windows — unnecessary for a create/write/remove helper.
struct TestTempDir(PathBuf);

impl TestTempDir {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("vicut_cli_test_{}_{n}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create test temp dir");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli_bin_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_vicut"))
}

fn run_cli(args: &[&str]) -> (i32, String, String) {
    let bin = cli_bin_path();
    let mut cmd = Command::new(&bin);
    cmd.args(args);
    let output = cmd.output().expect("Failed to run CLI");
    let status = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (status, stdout, stderr)
}

fn create_test_project() -> Project {
    let mut project = Project::new(
        "test_proj_1",
        "Test Project",
        1920,
        1080,
        FrameRate::fps30(),
        "main",
    )
    .expect("Failed to create project");

    // Add overlay track
    project
        .add_track("overlay1", TrackKind::Overlay, "Overlay 1")
        .unwrap();

    // Add clips
    let main_track_id = project.tracks.main.id.clone();
    let overlay_track_id = project.tracks.overlay[0].id.clone();

    let clip1 = Clip {
        id: "clip1".to_string(),
        track_id: main_track_id.clone(),
        name: "Main Clip".to_string(),
        start: MediaTime::ZERO,
        duration: MediaTime::from_ticks(120000), // 1 second at 30fps
        source_in: MediaTime::ZERO,
        speed: 1.0,
        volume: 1.0,
        fade_in: MediaTime::ZERO,
        fade_out: MediaTime::ZERO,
        asset_id: Some("asset_1".to_string()),
        keyframes: vec![],
        effects: vec![],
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

    let clip2 = Clip {
        id: "clip2".to_string(),
        track_id: overlay_track_id.clone(),
        name: "Overlay Clip".to_string(),
        start: MediaTime::from_ticks(60000), // 0.5 seconds
        duration: MediaTime::from_ticks(60000),
        source_in: MediaTime::ZERO,
        speed: 1.0,
        volume: 1.0,
        fade_in: MediaTime::from_ticks(1000),
        fade_out: MediaTime::from_ticks(1000),
        asset_id: Some("asset_2".to_string()),
        keyframes: vec![],
        effects: vec![],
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

    project.add_clip(clip1).unwrap();
    project.add_clip(clip2).unwrap();

    project
}

fn write_test_project(project: &Project, path: &PathBuf) {
    let json = serde_json::json!({
        "version": 4,
        "project": {
            "id": project.id,
            "name": project.name,
            "width": project.width,
            "height": project.height,
            "fps": { "numerator": project.fps.numerator, "denominator": project.fps.denominator },
            "tracks": {
                "main": {
                    "id": project.tracks.main.id,
                    "kind": "main",
                    "name": project.tracks.main.name,
                    "muted": project.tracks.main.muted,
                    "locked": project.tracks.main.locked,
                    "visible": project.tracks.main.visible,
                    "solo": project.tracks.main.solo,
                    "clips": project.tracks.main.clips.iter().map(|c| serde_json::json!({
                        "id": c.id,
                        "trackId": c.track_id,
                        "name": c.name,
                        "start": c.start.as_ticks(),
                        "duration": c.duration.as_ticks(),
                        "sourceIn": c.source_in.as_ticks(),
                        "speed": c.speed,
                        "volume": c.volume,
                        "fadeInTicks": c.fade_in.as_ticks(),
                        "fadeOutTicks": c.fade_out.as_ticks(),
                        "assetId": c.asset_id,
                        "keyframes": {},
                        "effects": [],
                        "transform": {},
                        "timeMap": {},
                    })).collect::<Vec<_>>(),
                },
                "overlay": project.tracks.overlay.iter().map(|t| serde_json::json!({
                    "id": t.id,
                    "kind": "overlay",
                    "name": t.name,
                    "muted": t.muted,
                    "locked": t.locked,
                    "visible": t.visible,
                    "solo": t.solo,
                    "clips": t.clips.iter().map(|c| serde_json::json!({
                        "id": c.id,
                        "trackId": c.track_id,
                        "name": c.name,
                        "start": c.start.as_ticks(),
                        "duration": c.duration.as_ticks(),
                        "sourceIn": c.source_in.as_ticks(),
                        "speed": c.speed,
                        "volume": c.volume,
                        "fadeInTicks": c.fade_in.as_ticks(),
                        "fadeOutTicks": c.fade_out.as_ticks(),
                        "assetId": c.asset_id,
                        "keyframes": {},
                        "effects": [],
                        "transform": {},
                        "timeMap": {},
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
                "audio": [],
            },
            "captions": [],
            "markers": [],
            "transitions": [],
        }
    })
    .to_string();

    fs::write(path, json).expect("Failed to write test project");
}

#[test]
fn test_cli_validate_valid_project() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("valid_project.json");
    write_test_project(&project, &project_path);

    let (status, stdout, stderr) = run_cli(&["validate", project_path.to_str().unwrap()]);
    assert_eq!(status, 0, "CLI validate failed: {}", stderr);
    assert!(stdout.contains("Project is valid"));
    assert!(stdout.contains("Test Project"));
    assert!(stdout.contains("1920x1080"));
}

#[test]
fn test_cli_validate_invalid_project() {
    // Create a project with invalid data (negative start)
    let mut project = create_test_project();
    project.tracks.main.clips[0].start = MediaTime::from_ticks(-1000);

    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("invalid_project.json");
    write_test_project(&project, &project_path);

    let (status, _stdout, stderr) = run_cli(&["validate", project_path.to_str().unwrap()]);
    assert_ne!(status, 0, "CLI validate should fail for invalid project");
    assert!(stderr.contains("NEGATIVE_START") || stderr.contains("validation failed"));
}

#[test]
fn test_cli_validate_json_output() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("valid_project.json");
    write_test_project(&project, &project_path);

    let (status, stdout, stderr) = run_cli(&[
        "validate",
        project_path.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(status, 0, "CLI validate failed: {}", stderr);
    let result: serde_json::Value =
        serde_json::from_str(&stdout).expect("Output should be valid JSON");
    assert_eq!(result["valid"], true);
    assert!(result["errors"].as_array().unwrap().is_empty());
}

#[test]
fn test_cli_inspect_text_output() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("test_project.json");
    write_test_project(&project, &project_path);

    let (status, stdout, stderr) = run_cli(&["inspect", project_path.to_str().unwrap()]);
    assert_eq!(status, 0, "CLI inspect failed: {}", stderr);
    assert!(stdout.contains("Project"));
    assert!(stdout.contains("Tracks"));
    assert!(stdout.contains("Clips"));
    assert!(stdout.contains("Main Clip"));
    assert!(stdout.contains("Overlay Clip"));
}

#[test]
fn test_cli_inspect_json_output() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("test_project.json");
    write_test_project(&project, &project_path);

    let (status, stdout, stderr) = run_cli(&[
        "inspect",
        project_path.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(status, 0, "CLI inspect failed: {}", stderr);
    let result: serde_json::Value =
        serde_json::from_str(&stdout).expect("Output should be valid JSON");
    assert_eq!(result["project"]["name"], "Test Project");
    assert_eq!(result["tracks"].as_array().unwrap().len(), 2); // main + overlay
    assert_eq!(result["clips"].as_array().unwrap().len(), 2);
}

#[test]
fn test_cli_render_plan_json_output() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("test_project.json");
    write_test_project(&project, &project_path);

    let (status, stdout, stderr) = run_cli(&[
        "render-plan",
        project_path.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(status, 0, "CLI render-plan failed: {}", stderr);
    let plan: serde_json::Value =
        serde_json::from_str(&stdout).expect("Output should be valid JSON");
    assert_eq!(plan["version"], 4);
    assert_eq!(plan["projectName"], "Test Project");
    assert_eq!(plan["width"], 1920);
    assert_eq!(plan["height"], 1080);
    assert!(plan["segments"].as_array().unwrap().len() >= 2);
}

#[test]
fn test_cli_render_plan_deterministic_hash() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("test_project.json");
    write_test_project(&project, &project_path);

    // Run twice and verify hash is the same
    let (status1, stdout1, _) = run_cli(&[
        "render-plan",
        project_path.to_str().unwrap(),
        "--format",
        "hash",
    ]);
    let (status2, stdout2, _) = run_cli(&[
        "render-plan",
        project_path.to_str().unwrap(),
        "--format",
        "hash",
    ]);
    assert_eq!(status1, 0);
    assert_eq!(status2, 0);
    assert_eq!(
        stdout1.trim(),
        stdout2.trim(),
        "Hash should be deterministic"
    );
    assert!(stdout1.starts_with("fnv1a_"));
    // Hash token is "fnv1a_" + 8 hex digits; stdout adds a trailing newline.
    assert_eq!(stdout1.trim().len(), "fnv1a_".len() + 8);
}

#[test]
fn test_cli_edl_output() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("test_project.json");
    write_test_project(&project, &project_path);

    let (status, stdout, stderr) = run_cli(&["edl", project_path.to_str().unwrap()]);
    assert_eq!(status, 0, "CLI edl failed: {}", stderr);
    assert!(stdout.starts_with("# VICUT EDL v4"));
    assert!(stdout.contains("Test Project"));
    assert!(stdout.contains("1920x1080"));
    assert!(stdout.contains("Main Clip"));
    assert!(stdout.contains("Overlay Clip"));
}

#[test]
fn test_cli_new_project() {
    let temp_dir = TestTempDir::new();
    let output_path = temp_dir.path().join("new_project.json");

    let (status, stdout, stderr) = run_cli(&[
        "new",
        "--output",
        output_path.to_str().unwrap(),
        "--name",
        "New Project",
        "--width",
        "1280",
        "--height",
        "720",
        "--fps",
        "24",
    ]);
    assert_eq!(status, 0, "CLI new failed: {}", stderr);
    assert!(stdout.contains("Created project"));
    assert!(output_path.exists());

    // Validate the created project
    let (status, stdout, stderr) = run_cli(&["validate", output_path.to_str().unwrap()]);
    assert_eq!(status, 0, "CLI validate failed: {}", stderr);
    assert!(stdout.contains("New Project"));
}

#[test]
fn test_cli_new_project_defaults() {
    let temp_dir = TestTempDir::new();
    let output_path = temp_dir.path().join("default_project.json");

    let (status, _stdout, stderr) = run_cli(&["new", "--output", output_path.to_str().unwrap()]);
    assert_eq!(status, 0, "CLI new failed: {}", stderr);
    assert!(output_path.exists());

    // Validate the created project
    let (status, stdout, stderr) = run_cli(&["validate", output_path.to_str().unwrap()]);
    assert_eq!(status, 0, "CLI validate failed: {}", stderr);
    assert!(stdout.contains("Untitled Project"));
}

#[test]
fn test_cli_help() {
    let (status, stdout, _stderr) = run_cli(&["--help"]);
    assert_eq!(status, 0);
    assert!(stdout.contains("VICUT headless CLI"));
    assert!(stdout.contains("validate"));
    assert!(stdout.contains("inspect"));
    assert!(stdout.contains("render-plan"));
    assert!(stdout.contains("edl"));
    assert!(stdout.contains("export"));
    assert!(stdout.contains("new"));
}

#[test]
fn test_cli_subcommand_help() {
    let (status, stdout, _stderr) = run_cli(&["validate", "--help"]);
    assert_eq!(status, 0);
    assert!(stdout.contains("validate"));
    assert!(stdout.contains("--format"));
}

#[test]
fn test_cli_validate_invalid_project_json_format() {
    // Semantic validation failure must be REPORTED as JSON ("valid": false
    // with the error list), not hidden behind a loader bail.
    let mut project = create_test_project();
    project.tracks.main.clips[0].start = MediaTime::from_ticks(-1000);

    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("invalid_project.json");
    write_test_project(&project, &project_path);

    let (status, stdout, _stderr) = run_cli(&[
        "validate",
        project_path.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_ne!(status, 0, "invalid project must exit non-zero");
    let result: serde_json::Value =
        serde_json::from_str(&stdout).expect("Output should be valid JSON");
    assert_eq!(result["valid"], false);
    let errors = result["errors"]
        .as_array()
        .expect("errors must be an array");
    assert!(
        !errors.is_empty(),
        "expected validation errors, got: {result}"
    );
}

#[test]
fn test_cli_validate_malformed_json() {
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("malformed.json");
    fs::write(&project_path, "{ this is not json").unwrap();

    let (status, _stdout, _stderr) = run_cli(&["validate", project_path.to_str().unwrap()]);
    assert_ne!(status, 0, "malformed JSON must exit non-zero");
}

#[test]
fn test_cli_export_plan_only() {
    let project = create_test_project();
    let temp_dir = TestTempDir::new();
    let project_path = temp_dir.path().join("test_project.json");
    write_test_project(&project, &project_path);
    let output_path = temp_dir.path().join("out.mp4");

    let (status, _stdout, stderr) = run_cli(&[
        "export",
        project_path.to_str().unwrap(),
        "--output",
        output_path.to_str().unwrap(),
        "--plan-only",
    ]);
    assert_eq!(status, 0, "CLI export --plan-only failed: {}", stderr);
    assert!(
        output_path.with_extension("plan.json").exists(),
        "plan.json sidecar missing"
    );
    assert!(
        output_path.with_extension("edl").exists(),
        "edl sidecar missing"
    );
    assert!(!output_path.exists(), "plan-only must not encode an MP4");
}

/// Write a minimal 320x240 project whose single clip references `clip.mp4`
/// beside the project file (asset ids are paths relative to the project).
fn write_export_fixture(dir: &std::path::Path) -> PathBuf {
    let project_path = dir.join("export_project.json");
    let json = serde_json::json!({
        "version": 4,
        "project": {
            "id": "export_test",
            "name": "Export Test",
            "width": 320,
            "height": 240,
            "fps": { "numerator": 30, "denominator": 1 },
            "tracks": {
                "main": {
                    "id": "main",
                    "kind": "main",
                    "name": "Main",
                    "clips": [{
                        "id": "clip1",
                        "trackId": "main",
                        "name": "Clip One",
                        "start": 0,
                        "duration": 240000,
                        "sourceIn": 0,
                        "speed": 1.0,
                        "volume": 1.0,
                        "fadeInTicks": 0,
                        "fadeOutTicks": 0,
                        "assetId": "clip.mp4",
                        "keyframes": {},
                        "effects": [],
                        "transform": {},
                        "timeMap": {},
                    }],
                },
                "overlay": [],
                "audio": [],
            },
            "captions": [],
            "markers": [],
            "transitions": [],
        }
    })
    .to_string();
    fs::write(&project_path, json).expect("Failed to write export fixture");
    project_path
}

#[test]
fn test_cli_export_real_mp4() {
    // Skip gracefully when ffmpeg is unavailable on this machine.
    let bins = match vicut_media::MediaBinaries::discover() {
        Ok(bins) => bins,
        Err(_) => return,
    };

    let temp_dir = TestTempDir::new();
    let dir = temp_dir.path();
    let media_path = dir.join("clip.mp4");

    // Generate a 2s 320x240 clip with video + tone via lavfi.
    let gen_out = Command::new(&bins.ffmpeg)
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:r=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:d=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&media_path)
        .output()
        .expect("Failed to run ffmpeg to generate fixture media");
    assert!(
        gen_out.status.success(),
        "fixture generation failed: {}",
        String::from_utf8_lossy(&gen_out.stderr)
    );

    let project_path = write_export_fixture(dir);
    let output_path = dir.join("exported.mp4");

    let (status, stdout, stderr) = run_cli(&[
        "export",
        project_path.to_str().unwrap(),
        "--output",
        output_path.to_str().unwrap(),
    ]);
    assert_eq!(
        status, 0,
        "CLI export failed: stdout={stdout} stderr={stderr}"
    );
    assert!(output_path.exists(), "exported MP4 missing");
    let size = fs::metadata(&output_path).unwrap().len();
    assert!(size > 0, "exported MP4 is empty");

    let info = vicut_media::probe_media(&bins, &output_path).expect("exported MP4 must probe");
    assert!(info.has_video, "exported MP4 has no video stream");
    assert!(info.has_audio, "exported MP4 has no audio stream");
    assert_eq!((info.width, info.height), (320, 240));
}
