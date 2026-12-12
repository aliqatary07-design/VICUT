//! Binary discovery and the safe child-process runner.
//!
//! Discovery order for each tool (`ffmpeg`, `ffprobe`):
//! 1. `$VICUT_FFMPEG` / `$VICUT_FFPROBE` environment variables.
//! 2. A sibling of the current executable (packaged sidecar binaries).
//! 3. The system `PATH`.
//! 4. Dev workspace fallback: `tools/ffmpeg/` at the workspace root —
//!    a gitignored local sidecar copy for development machines.
//!
//! All invocations use `Command::args`; a shell is never involved, so paths
//! and filter strings cannot be interpreted as shell syntax. Stderr kept in
//! errors is bounded to [`MAX_STDERR_CHARS`](super::error::MAX_STDERR_CHARS).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::error::{MediaError, bounded_stderr};

/// Resolved `ffmpeg` (required) and `ffprobe` (optional) binaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaBinaries {
    pub ffmpeg: PathBuf,
    pub ffprobe: Option<PathBuf>,
}

impl MediaBinaries {
    /// Locate `ffmpeg`/`ffprobe` per the order documented on this module.
    ///
    /// Fails with [`MediaError::MissingBinary`] only when `ffmpeg` cannot be
    /// found anywhere; `ffprobe` absence is fine (probing falls back to
    /// parsing `ffmpeg -i` output, see [`crate::probe`]).
    pub fn discover() -> Result<Self, MediaError> {
        let ffmpeg = resolve_tool("ffmpeg", "VICUT_FFMPEG").ok_or(MediaError::MissingBinary {
            tool: "ffmpeg",
            env: "VICUT_FFMPEG",
        })?;
        let ffprobe = resolve_tool("ffprobe", "VICUT_FFPROBE");
        Ok(MediaBinaries { ffmpeg, ffprobe })
    }

    /// Like [`Self::discover`], but honours a user-configured FFmpeg path
    /// (Settings → Engine) when it points at an existing file. A stale
    /// override is ignored rather than trusted.
    pub fn discover_with_override(override_path: Option<&Path>) -> Result<Self, MediaError> {
        if let Some(path) = override_path {
            if path.is_file() {
                let ffprobe = resolve_tool("ffprobe", "VICUT_FFPROBE");
                return Ok(MediaBinaries {
                    ffmpeg: path.to_path_buf(),
                    ffprobe,
                });
            }
        }
        Self::discover()
    }

    /// Run ffmpeg and return its stdout on success; on non-zero exit the
    /// (bounded) stderr becomes a typed [`MediaError::CommandFailed`].
    pub fn ffmpeg_stdout(&self, args: &[OsString]) -> Result<Vec<u8>, MediaError> {
        run_for_stdout(&self.ffmpeg, "ffmpeg", args)
    }

    /// Run ffmpeg and capture its stderr regardless of exit status.
    /// `ffmpeg -i <file>` (the probe fallback) prints stream info and then
    /// exits non-zero, so its callers care about the text, not the code.
    pub fn ffmpeg_stderr(&self, args: &[OsString]) -> Result<String, MediaError> {
        run_capture_stderr(&self.ffmpeg, "ffmpeg", args)
    }
}

/// Return the first line of `ffmpeg -version` (e.g. `"ffmpeg version
/// 6.1.1-essentials_build-www.gyan.dev"`), for diagnostics/UI display.
pub fn ffmpeg_version(bins: &MediaBinaries) -> Result<String, MediaError> {
    let out = bins.ffmpeg_stdout(&os_args(&["-version"]))?;
    let text = String::from_utf8_lossy(&out);
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    if first.is_empty() {
        return Err(MediaError::invalid_media(
            &bins.ffmpeg,
            "ffmpeg -version produced no output",
        ));
    }
    Ok(first.to_string())
}

/// Candidate file names for a tool on this platform.
fn exe_names(tool: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![format!("{tool}.exe"), tool.to_string()]
    } else {
        vec![tool.to_string()]
    }
}

/// First candidate that exists as a file.
fn first_existing<'a>(mut candidates: impl Iterator<Item = PathBuf> + 'a) -> Option<PathBuf> {
    candidates.find(|p| p.is_file())
}

fn sibling_candidates(tool: &str) -> Vec<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    match exe_dir {
        Some(dir) => exe_names(tool).iter().map(|n| dir.join(n)).collect(),
        None => Vec::new(),
    }
}

fn path_candidates(tool: &str) -> Vec<PathBuf> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let mut out = Vec::new();
    for dir in std::env::split_paths(&path_var) {
        for name in exe_names(tool) {
            out.push(dir.join(name));
        }
    }
    out
}

/// Workspace roots guessed from the current exe / working directory,
/// used only for the dev fallback below.
fn dev_fallback_candidates(tool: &str) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        roots.extend(exe.ancestors().map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        roots.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    let mut out = Vec::new();
    for root in roots {
        for name in exe_names(tool) {
            out.push(root.join("tools/ffmpeg").join(name));
        }
    }
    out
}

/// Candidates under `%LOCALAPPDATA%\VICUT\bin` — where the Settings →
/// Engine "Download Media Engine" bootstrapper installs `ffmpeg.exe`
/// for slim builds that ship without a sidecar.
fn local_bin_candidates(tool: &str) -> Vec<PathBuf> {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let dir = PathBuf::from(base).join("VICUT").join("bin");
    exe_names(tool).iter().map(|n| dir.join(n)).collect()
}

fn resolve_tool(tool: &'static str, env_var: &str) -> Option<PathBuf> {
    // 1) Explicit override. An explicitly configured path that does not
    //    exist is ignored rather than silently trusted.
    if let Some(value) = std::env::var_os(env_var) {
        let candidate = PathBuf::from(&value);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    // 2) Sibling of the running executable, 3) downloaded engine cache
    // (%LOCALAPPDATA%\VICUT\bin), 4) PATH, 5) dev fallback.
    first_existing(sibling_candidates(tool).into_iter())
        .or_else(|| first_existing(local_bin_candidates(tool).into_iter()))
        .or_else(|| first_existing(path_candidates(tool).into_iter()))
        .or_else(|| first_existing(dev_fallback_candidates(tool).into_iter()))
}

/// Build an argv vector from string parts (paths are pushed separately via
/// `OsString` so non-UTF-8 paths survive).
pub(crate) fn os_args(parts: &[&str]) -> Vec<OsString> {
    parts.iter().map(OsString::from).collect()
}

/// Append a filesystem path to an argv vector under construction.
pub(crate) fn push_path(args: &mut Vec<OsString>, path: &Path) {
    args.push(path.as_os_str().to_os_string());
}

fn spawn_output(bin: &Path, tool: &'static str, args: &[OsString]) -> Result<Output, MediaError> {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    no_window(&mut cmd);
    cmd.output().map_err(|source| MediaError::Spawn {
        tool,
        path: bin.to_path_buf(),
        source,
    })
}

/// Suppress the console window for child processes on Windows
/// (`CREATE_NO_WINDOW`, so FFmpeg never flashes a console).
fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Run a binary, returning stdout bytes; non-zero exit → `CommandFailed`.
pub fn run_for_stdout(
    bin: &Path,
    tool: &'static str,
    args: &[OsString],
) -> Result<Vec<u8>, MediaError> {
    let output = spawn_output(bin, tool, args)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(MediaError::command_failed(
            tool,
            &output.status.to_string(),
            &String::from_utf8_lossy(&output.stderr),
        ))
    }
}

/// Run a binary and return its stderr text (bounded) regardless of the exit
/// status. Spawn failure is still a hard error.
pub fn run_capture_stderr(
    bin: &Path,
    tool: &'static str,
    args: &[OsString],
) -> Result<String, MediaError> {
    let output = spawn_output(bin, tool, args)?;
    Ok(bounded_stderr(&String::from_utf8_lossy(&output.stderr)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_existing_skips_missing_candidates() {
        let dir =
            std::env::temp_dir().join(format!("vicut-media-process-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let present = dir.join("ffmpeg.exe");
        std::fs::write(&present, b"stub").unwrap();
        let missing = dir.join("does-not-exist.exe");
        let found = first_existing([missing, present.clone()].into_iter());
        assert_eq!(found, Some(present));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn exe_names_include_platform_variant() {
        let names = exe_names("ffmpeg");
        assert!(names.iter().any(|n| n.contains("ffmpeg")));
        if cfg!(windows) {
            assert!(names.iter().any(|n| n.ends_with(".exe")));
        }
    }
}
