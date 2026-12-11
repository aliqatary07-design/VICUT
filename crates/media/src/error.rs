use std::path::{Path, PathBuf};

use thiserror::Error;

/// Hard cap on child-process stderr retained in errors, so a chatty
/// ffmpeg/ffprobe failure can never balloon memory or logs.
pub const MAX_STDERR_CHARS: usize = 8_192;

/// Truncate text to at most `MAX_STDERR_CHARS` characters (char-boundary safe).
pub fn bounded_stderr(text: &str) -> String {
    text.chars().take(MAX_STDERR_CHARS).collect()
}

/// Typed failures for every operation in this crate. Nothing panics on
/// malformed media, missing binaries, or child-process failure.
#[derive(Debug, Error)]
pub enum MediaError {
    #[error(
        "{tool} binary not found (searched ${env}, the directory of the current \
         executable, PATH, and the workspace dev fallback)"
    )]
    MissingBinary {
        tool: &'static str,
        env: &'static str,
    },

    #[error("failed to run {tool} ({path}): {source}")]
    Spawn {
        tool: &'static str,
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("{tool} exited with {status}: {stderr}")]
    CommandFailed {
        tool: &'static str,
        status: String,
        stderr: String,
    },

    #[error("could not probe {path}: {reason}")]
    InvalidMedia { path: PathBuf, reason: String },

    #[error("could not parse probe output for {path}: {reason}")]
    ProbeParse { path: PathBuf, reason: String },

    #[error("decode failed for {path} at tick {tick}: {reason}")]
    Decode {
        path: PathBuf,
        tick: i64,
        reason: String,
    },

    #[error("invalid export spec: {reason}")]
    InvalidExport { reason: String },

    #[error("compositing failed: {reason}")]
    InvalidComposite { reason: String },

    #[error("export cancelled")]
    Cancelled,

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl MediaError {
    pub fn invalid_media(path: &Path, reason: impl Into<String>) -> Self {
        MediaError::InvalidMedia {
            path: path.to_path_buf(),
            reason: reason.into(),
        }
    }

    pub fn command_failed(tool: &'static str, status: &str, stderr: &str) -> Self {
        MediaError::CommandFailed {
            tool,
            status: status.to_string(),
            stderr: bounded_stderr(stderr),
        }
    }
}
