//! Batch render queue over [`ExportJob`] (Phase 6).

use std::path::PathBuf;

use vicut_engine_api::{CanvasSize, EngineError, EngineResult};

use crate::{ExportJob, ExportJobState};

/// One queued export item with its target path and canvas.
#[derive(Clone, Debug)]
pub struct QueuedExport {
    pub id: u64,
    pub label: String,
    pub output_path: PathBuf,
    pub canvas: CanvasSize,
    pub job: ExportJob,
}

/// Ordered FIFO batch render queue: at most one job runs at a time.
#[derive(Clone, Debug, Default)]
pub struct RenderQueue {
    next_id: u64,
    items: Vec<QueuedExport>,
}

impl RenderQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueue a new export job. Returns its assigned queue ID.
    pub fn enqueue(
        &mut self,
        label: impl Into<String>,
        output_path: PathBuf,
        canvas: CanvasSize,
        total_frames: u64,
    ) -> EngineResult<u64> {
        canvas.validate()?;
        self.next_id += 1;
        let id = self.next_id;
        let job = ExportJob::new(format!("export-{id}"), canvas, total_frames)?;
        self.items.push(QueuedExport {
            id,
            label: label.into(),
            output_path,
            canvas,
            job,
        });
        Ok(id)
    }

    /// Start the next queued job if no job is currently running.
    pub fn start_next(&mut self) -> EngineResult<Option<u64>> {
        if self
            .items
            .iter()
            .any(|item| item.job.state() == ExportJobState::Running)
        {
            return Ok(None);
        }
        let Some(item) = self
            .items
            .iter_mut()
            .find(|item| item.job.state() == ExportJobState::Queued)
        else {
            return Ok(None);
        };
        item.job.start()?;
        Ok(Some(item.id))
    }

    /// Mutable access to a job by queue ID.
    pub fn get_mut(&mut self, id: u64) -> EngineResult<&mut QueuedExport> {
        self.items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or(EngineError::InvalidArgument("unknown export job id"))
    }

    /// Cancel a queued or running job by ID.
    pub fn cancel(&mut self, id: u64) -> EngineResult<()> {
        self.get_mut(id)?.job.cancel()
    }

    /// Immutable view of all jobs in submission order.
    #[must_use]
    pub fn items(&self) -> &[QueuedExport] {
        &self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_runs_one_job_at_a_time_and_advances() {
        let mut q = RenderQueue::new();
        let canvas = CanvasSize::new(1920, 1080).unwrap();
        let id1 = q
            .enqueue("First", PathBuf::from("out1.mp4"), canvas, 100)
            .unwrap();
        let id2 = q
            .enqueue("Second", PathBuf::from("out2.mp4"), canvas, 50)
            .unwrap();

        assert_eq!(q.start_next().unwrap(), Some(id1));
        // Second cannot start while first is running.
        assert_eq!(q.start_next().unwrap(), None);

        q.get_mut(id1).unwrap().job.complete().unwrap();
        assert_eq!(q.start_next().unwrap(), Some(id2));
        q.cancel(id2).unwrap();
        assert_eq!(
            q.items().iter().find(|i| i.id == id2).unwrap().job.state(),
            ExportJobState::Cancelled
        );
    }
}
