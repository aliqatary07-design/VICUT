//! `vicut-export` — V2 export crate.
//!
//! Phase 0 ships the export-job contract the Phase 6 render queue is built
//! on: a guarded state machine ([`ExportJob`]) with frame progress and a
//! [`Revision`](vicut_engine_api::Revision) generation token. Every
//! successful transition bumps the revision exactly once, so UI observers
//! can discard stale progress events instead of rendering out-of-order
//! updates. Cancellation is a first-class transition: a cancelled job can
//! never be reported as completed, and no truncated file is ever presented
//! as success (same rule as the current `vicut-media` exporter).
//!
//! The native Media Foundation hardware-encoder pipeline that executes
//! these jobs lands in Phase 6 behind this contract.

use vicut_engine_api::{CanvasSize, EngineError, EngineResult, Revision};

pub mod interchange;
pub mod mf_encoder;
pub mod pack;
pub mod queue;
pub use interchange::{to_fcpxml, to_otio_json};
pub use mf_encoder::{EncoderInfo, HardwareEncoderKind, MfSinkWriterEncoder, probe_h264_encoders};
pub use pack::{PackManifest, bundle_vicutpack};
pub use queue::{QueuedExport, RenderQueue};

/// Lifecycle of one export job.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExportJobState {
    #[default]
    Queued,
    Running,
    Completed,
    Cancelled,
    Failed,
}

/// One queued export: frame total + guarded progress. The id and canvas
/// are validated at construction; the render queue (Phase 6) owns their
/// storage alongside the job, so they are not duplicated here.
#[derive(Clone, Debug)]
pub struct ExportJob {
    total_frames: u64,
    done_frames: u64,
    state: ExportJobState,
    revision: Revision,
    failure_reason: Option<String>,
}

impl ExportJob {
    pub fn new(id: impl Into<String>, canvas: CanvasSize, total_frames: u64) -> EngineResult<Self> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(EngineError::InvalidArgument(
                "export job id must not be empty",
            ));
        }
        canvas.validate()?;
        Ok(Self {
            total_frames,
            done_frames: 0,
            state: ExportJobState::Queued,
            revision: Revision::default(),
            failure_reason: None,
        })
    }

    #[must_use]
    pub fn state(&self) -> ExportJobState {
        self.state
    }

    #[must_use]
    pub fn revision(&self) -> Revision {
        self.revision
    }

    #[must_use]
    pub fn done_frames(&self) -> u64 {
        self.done_frames
    }

    /// Actionable failure message recorded by [`ExportJob::fail`]; `None`
    /// unless the job failed. Surfaced to the user verbatim (zero silent
    /// failures) — encoder errors must never be swallowed into a bare
    /// `Failed` state.
    #[must_use]
    pub fn failure_reason(&self) -> Option<&str> {
        self.failure_reason.as_deref()
    }

    fn transition(&mut self, allowed: &[ExportJobState], next: ExportJobState) -> EngineResult<()> {
        if !allowed.contains(&self.state) {
            return Err(EngineError::InvalidArgument(
                "invalid export job state transition",
            ));
        }
        self.state = next;
        self.revision = self.revision.next();
        Ok(())
    }

    /// `Queued -> Running`.
    pub fn start(&mut self) -> EngineResult<()> {
        self.transition(&[ExportJobState::Queued], ExportJobState::Running)
    }

    /// Record `done_frames` rendered frames (running jobs only). Progress
    /// is monotonic: it may stay level or advance, never move backwards
    /// or past the total.
    pub fn set_progress(&mut self, done_frames: u64) -> EngineResult<()> {
        if self.state != ExportJobState::Running {
            return Err(EngineError::InvalidArgument(
                "progress can only be reported for a running export job",
            ));
        }
        if done_frames < self.done_frames {
            return Err(EngineError::InvalidArgument(
                "export progress must not move backwards",
            ));
        }
        if done_frames > self.total_frames {
            return Err(EngineError::InvalidArgument(
                "export progress exceeds the total frame count",
            ));
        }
        if done_frames != self.done_frames {
            self.done_frames = done_frames;
            self.revision = self.revision.next();
        }
        Ok(())
    }

    /// `Running -> Completed`; snaps progress to the total.
    pub fn complete(&mut self) -> EngineResult<()> {
        if self.state != ExportJobState::Running {
            return Err(EngineError::InvalidArgument(
                "invalid export job state transition",
            ));
        }
        self.done_frames = self.total_frames;
        self.transition(&[ExportJobState::Running], ExportJobState::Completed)
    }

    /// `Queued|Running -> Cancelled`.
    pub fn cancel(&mut self) -> EngineResult<()> {
        self.transition(
            &[ExportJobState::Queued, ExportJobState::Running],
            ExportJobState::Cancelled,
        )
    }

    /// `Queued|Running -> Failed`, recording the actionable `reason`
    /// (required, non-empty) for the user-facing diagnostic.
    pub fn fail(&mut self, reason: impl Into<String>) -> EngineResult<()> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(EngineError::InvalidArgument(
                "export failure reason must not be empty",
            ));
        }
        if !matches!(self.state, ExportJobState::Queued | ExportJobState::Running) {
            return Err(EngineError::InvalidArgument(
                "invalid export job state transition",
            ));
        }
        self.failure_reason = Some(reason);
        self.transition(
            &[ExportJobState::Queued, ExportJobState::Running],
            ExportJobState::Failed,
        )
    }

    /// Progress in permille (0..=1000) for UI bars.
    #[must_use]
    pub fn progress_permille(&self) -> u32 {
        if self.total_frames == 0 {
            return if self.state == ExportJobState::Completed {
                1000
            } else {
                0
            };
        }
        (u128::from(self.done_frames) * 1000 / u128::from(self.total_frames)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(total_frames: u64) -> ExportJob {
        ExportJob::new("job-1", CanvasSize::new(1920, 1080).unwrap(), total_frames).unwrap()
    }

    #[test]
    fn happy_path_queued_running_completed() {
        let mut job = job(300);
        assert_eq!(job.state(), ExportJobState::Queued);
        assert_eq!(job.revision().0, 0);
        job.start().unwrap();
        assert_eq!(job.state(), ExportJobState::Running);
        assert_eq!(job.revision().0, 1);
        job.set_progress(150).unwrap();
        assert_eq!(job.progress_permille(), 500);
        assert_eq!(job.revision().0, 2);
        job.complete().unwrap();
        assert_eq!(job.state(), ExportJobState::Completed);
        assert_eq!(job.done_frames(), 300);
        assert_eq!(job.progress_permille(), 1000);
    }

    #[test]
    fn invalid_transitions_are_errors() {
        let mut job = job(10);
        assert!(job.complete().is_err(), "cannot complete a queued job");
        assert!(job.set_progress(1).is_err(), "no progress before start");
        job.start().unwrap();
        assert!(job.start().is_err(), "cannot start twice");
        job.cancel().unwrap();
        assert!(job.complete().is_err(), "cancelled is terminal");
        assert!(job.start().is_err());
        assert_eq!(job.state(), ExportJobState::Cancelled);
    }

    #[test]
    fn progress_is_bound_checked_and_revision_only_moves_on_change() {
        let mut job = job(100);
        job.start().unwrap();
        let revision = job.revision();
        job.set_progress(0).unwrap();
        assert_eq!(
            job.revision(),
            revision,
            "unchanged progress is not a new generation"
        );
        assert!(job.set_progress(101).is_err());
        job.set_progress(50).unwrap();
        assert!(
            job.set_progress(49).is_err(),
            "progress must not move backwards"
        );
        assert_eq!(job.done_frames(), 50);
        assert_eq!(job.state(), ExportJobState::Running);
    }

    #[test]
    fn failure_records_an_actionable_reason() {
        let mut job = job(100);
        assert!(job.fail("  ").is_err(), "empty reason is not actionable");
        assert_eq!(job.failure_reason(), None);
        job.start().unwrap();
        job.fail("encoder device lost (NVENC error 0x8007000E)")
            .unwrap();
        assert_eq!(job.state(), ExportJobState::Failed);
        assert_eq!(
            job.failure_reason(),
            Some("encoder device lost (NVENC error 0x8007000E)")
        );
        assert!(job.fail("again").is_err(), "failed is terminal");
    }

    #[test]
    fn construction_validates_id_and_canvas() {
        assert!(ExportJob::new("  ", CanvasSize::new(16, 16).unwrap(), 10).is_err());
        assert!(
            ExportJob::new(
                "x",
                CanvasSize {
                    width: 0,
                    height: 16
                },
                10
            )
            .is_err()
        );
    }

    #[test]
    fn zero_frame_job_reports_completion_only_when_completed() {
        let mut job = job(0);
        assert_eq!(job.progress_permille(), 0);
        job.start().unwrap();
        job.complete().unwrap();
        assert_eq!(job.progress_permille(), 1000);
    }
}
