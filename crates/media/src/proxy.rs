//! Bounded background proxy manager (Phase 1).
//!
//! Proxies are **offline** background transcodes (smart proxies for
//! smooth scrubbing of heavy footage) — never part of the playback
//! path. The queue is bounded, every job carries a [`Revision`]
//! generation token, jobs are cancellable, and completed proxy files
//! are kept under a byte cap (Settings → Proxy disk cap): oldest
//! proxies are evicted (record + file) first.
//!
//! The default transcoder shells out to FFmpeg as an *interim* offline
//! tool until Phase 6 lands the Media Foundation encoder; the manager
//! itself is transcoder-agnostic ([`ProxyTranscoder`]).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use vicut_engine_api::{EngineError, EngineResult, Revision};

use crate::process::{MediaBinaries, os_args, push_path};

/// Maximum queued (not yet running) proxy jobs. Enqueue beyond this is
/// a typed `BackendFailure`, never an unbounded allocation.
const PROXY_QUEUE_CAPACITY: usize = 64;

/// Maximum job records retained in memory. Terminal states
/// (Ready/Failed/Cancelled) are pruned at enqueue once the map grows
/// past this bound, so a long session cannot grow it without limit.
const MAX_RETAINED_PROXY_JOBS: usize = 512;

/// One queued/running/finished proxy transcode.
#[derive(Debug)]
pub struct ProxyJob {
    pub id: u64,
    pub source: PathBuf,
    pub dest: PathBuf,
    pub max_width: u32,
    /// Generation token: bumps per enqueue so a re-proxy of the same
    /// source never collides with (or resurrects) a stale output.
    pub generation: Revision,
    /// Set when the manager shuts down (drop) to stop the job
    /// cooperatively; polled by the worker and by long-running
    /// transcoders.
    pub cancel: Arc<AtomicBool>,
}

/// Lifecycle of a [`ProxyJob`] (internal bookkeeping).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProxyJobState {
    Queued,
    Running,
    Ready,
    Failed(String),
    Cancelled,
}

impl ProxyJobState {
    fn is_terminal(&self) -> bool {
        matches!(
            self,
            ProxyJobState::Ready | ProxyJobState::Failed(_) | ProxyJobState::Cancelled
        )
    }
}

/// A completed proxy file kept under the disk cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProxyRecord {
    pub proxy_path: PathBuf,
    pub byte_size: u64,
    pub generation: Revision,
}

/// Runs one proxy job to completion. `Ok(byte_size)` on success,
/// `Err(reason)` on failure (`"cancelled"` when the job's cancel
/// flag was observed).
pub trait ProxyTranscoder: Send + Sync {
    fn run(&self, job: &ProxyJob) -> Result<u64, String>;
}

/// Interim FFmpeg transcoder: one scaled H.264 transcode per job,
/// cancellable mid-flight. **Offline only** — replaced by the native
/// Media Foundation encoder in Phase 6; never used for playback.
#[derive(Debug, Clone)]
pub struct FfmpegProxyTranscoder {
    binaries: MediaBinaries,
}

impl FfmpegProxyTranscoder {
    pub fn new(binaries: MediaBinaries) -> Self {
        FfmpegProxyTranscoder { binaries }
    }
}

impl ProxyTranscoder for FfmpegProxyTranscoder {
    fn run(&self, job: &ProxyJob) -> Result<u64, String> {
        if let Some(parent) = job.dest.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                format!(
                    "could not create proxy directory {}: {err}",
                    parent.display()
                )
            })?;
        }
        let filter = format!("scale='min({},iw)':-2", job.max_width.max(16));
        let mut args = os_args(&["-nostdin", "-v", "error", "-y", "-i"]);
        push_path(&mut args, &job.source);
        args.extend(os_args(&[
            "-vf", &filter, "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-an",
        ]));
        push_path(&mut args, &job.dest);
        let mut cmd = Command::new(&self.binaries.ffmpeg);
        cmd.args(&args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd
            .spawn()
            .map_err(|err| format!("could not start ffmpeg proxy transcode: {err}"))?;
        loop {
            if job.cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&job.dest);
                return Err("cancelled".to_string());
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    if !status.success() {
                        return Err(format!("ffmpeg proxy transcode exited with {status}"));
                    }
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(err) => {
                    return Err(format!("waiting on ffmpeg proxy transcode failed: {err}"));
                }
            }
        }
        let size = std::fs::metadata(&job.dest)
            .map_err(|err| format!("proxy output missing after transcode: {err}"))?
            .len();
        if size == 0 {
            return Err("ffmpeg proxy transcode produced an empty file".to_string());
        }
        Ok(size)
    }
}

/// Destination path for a proxy: `<source_dir>/.vicut-proxies/
/// <stem>_<width>p_g<generation>.mp4` (sibling of the source, so the
/// proxy travels with the project media).
pub fn proxy_path_for(source: &Path, max_width: u32, generation: Revision) -> PathBuf {
    let stem = source
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("proxy");
    let dir = source
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    dir.join(".vicut-proxies")
        .join(format!("{stem}_{max_width}p_g{}.mp4", generation.0))
}

struct Inner {
    cap_bytes: u64,
    total_bytes: u64,
    next_id: u64,
    counter: u64,
    jobs: HashMap<u64, (Arc<ProxyJob>, ProxyJobState)>,
    records: HashMap<PathBuf, ProxyRecord>,
    order: VecDeque<PathBuf>,
    errors: HashMap<PathBuf, String>,
}

/// Evict oldest completed proxies (record + file, best-effort: the
/// cap is a cache budget, and a file already deleted by the user is
/// not an error) until accounted bytes fit the cap.
fn enforce_cap(inner: &mut Inner) {
    while inner.total_bytes > inner.cap_bytes {
        let Some(oldest) = inner.order.pop_front() else {
            break;
        };
        if let Some(record) = inner.records.remove(&oldest) {
            inner.total_bytes = inner.total_bytes.saturating_sub(record.byte_size);
            inner.errors.remove(&oldest);
            let _ = std::fs::remove_file(&record.proxy_path);
        }
    }
}

/// Drop terminal job records until the in-memory bound holds.
/// Runs at enqueue under the same lock acquisition.
fn prune_terminal_jobs(inner: &mut Inner) {
    while inner.jobs.len() > MAX_RETAINED_PROXY_JOBS {
        let victim = inner
            .jobs
            .iter()
            .find(|(_, (_, state))| state.is_terminal())
            .map(|(id, _)| *id);
        match victim {
            Some(id) => {
                inner.jobs.remove(&id);
            }
            None => break,
        }
    }
}

/// Bounded, cancellable proxy job queue with one worker thread.
/// Dropping the manager cancels every job cooperatively (transcoders
/// poll `job.cancel`), then signals the worker and joins it, so
/// shutdown never waits out a full transcode.
pub struct ProxyManager {
    inner: Arc<Mutex<Inner>>,
    tx: Option<mpsc::SyncSender<Arc<ProxyJob>>>,
    worker: Option<std::thread::JoinHandle<()>>,
    closed: Arc<AtomicBool>,
}

impl ProxyManager {
    pub fn new(cap_bytes: u64, transcoder: Arc<dyn ProxyTranscoder>) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Arc<ProxyJob>>(PROXY_QUEUE_CAPACITY);
        let inner = Arc::new(Mutex::new(Inner {
            cap_bytes,
            total_bytes: 0,
            next_id: 1,
            counter: 0,
            jobs: HashMap::new(),
            records: HashMap::new(),
            order: VecDeque::new(),
            errors: HashMap::new(),
        }));
        let closed = Arc::new(AtomicBool::new(false));
        let worker_inner = Arc::clone(&inner);
        let worker_closed = Arc::clone(&closed);
        let worker = std::thread::spawn(move || {
            Self::run_worker(rx, worker_inner, transcoder, worker_closed);
        });
        ProxyManager {
            inner,
            tx: Some(tx),
            worker: Some(worker),
            closed,
        }
    }

    fn run_worker(
        rx: mpsc::Receiver<Arc<ProxyJob>>,
        inner: Arc<Mutex<Inner>>,
        transcoder: Arc<dyn ProxyTranscoder>,
        closed: Arc<AtomicBool>,
    ) {
        let set_state = |inner: &Arc<Mutex<Inner>>, id: u64, state: ProxyJobState| {
            let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((_, current)) = guard.jobs.get_mut(&id) {
                *current = state;
            }
        };
        loop {
            if closed.load(Ordering::Relaxed) {
                break;
            }
            let job = match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(job) => job,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if closed.load(Ordering::Relaxed) {
                break;
            }
            if job.cancel.load(Ordering::Relaxed) {
                set_state(&inner, job.id, ProxyJobState::Cancelled);
                continue;
            }
            set_state(&inner, job.id, ProxyJobState::Running);
            match transcoder.run(&job) {
                Ok(byte_size) => {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    // Re-proxy of the same source replaces its record
                    // (and file) instead of double-counting the cap.
                    if let Some(old) = guard.records.remove(&job.source) {
                        guard.total_bytes = guard.total_bytes.saturating_sub(old.byte_size);
                        guard.order.retain(|src| src != &job.source);
                        let _ = std::fs::remove_file(&old.proxy_path);
                    }
                    guard.records.insert(
                        job.source.clone(),
                        ProxyRecord {
                            proxy_path: job.dest.clone(),
                            byte_size,
                            generation: job.generation,
                        },
                    );
                    guard.order.push_back(job.source.clone());
                    guard.total_bytes += byte_size;
                    guard.errors.remove(&job.source);
                    if let Some((_, state)) = guard.jobs.get_mut(&job.id) {
                        *state = ProxyJobState::Ready;
                    }
                    enforce_cap(&mut guard);
                }
                Err(reason) => {
                    if job.cancel.load(Ordering::Relaxed) || reason == "cancelled" {
                        set_state(&inner, job.id, ProxyJobState::Cancelled);
                    } else {
                        let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                        guard.errors.insert(job.source.clone(), reason.clone());
                        if let Some((_, state)) = guard.jobs.get_mut(&job.id) {
                            *state = ProxyJobState::Failed(reason);
                        }
                    }
                }
            }
        }
    }

    /// Queue a proxy transcode of `source` at `max_width` pixels wide.
    /// Returns the job id. Fails typed when the source is not a file,
    /// the queue is full, or the worker is gone.
    pub fn enqueue(&self, source: &Path, max_width: u32) -> EngineResult<u64> {
        if !source.is_file() {
            return Err(EngineError::BackendFailure(format!(
                "proxy source is not a file: {}",
                source.display()
            )));
        }
        // Consume the id and generation atomically under this lock:
        // concurrent enqueues can never collide on id/dest. On the
        // failure paths below the job record is removed, leaving
        // harmless gaps in the id/generation sequences.
        let (job, id) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let id = guard.next_id;
            guard.next_id += 1;
            guard.counter += 1;
            let generation = Revision(guard.counter);
            let dest = proxy_path_for(source, max_width, generation);
            let job = Arc::new(ProxyJob {
                id,
                source: source.to_path_buf(),
                dest,
                max_width,
                generation,
                cancel: Arc::new(AtomicBool::new(false)),
            });
            guard
                .jobs
                .insert(id, (Arc::clone(&job), ProxyJobState::Queued));
            prune_terminal_jobs(&mut guard);
            (job, id)
        };
        if let Some(parent) = job.dest.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.jobs.remove(&id);
                EngineError::BackendFailure(format!(
                    "could not create proxy directory {}: {err}",
                    parent.display()
                ))
            })?;
        }
        let tx = self
            .tx
            .as_ref()
            .ok_or_else(|| EngineError::BackendFailure("proxy manager is shut down".to_string()))?;
        match tx.try_send(job) {
            Ok(()) => Ok(id),
            Err(mpsc::TrySendError::Full(_)) => {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.jobs.remove(&id);
                Err(EngineError::BackendFailure(format!(
                    "proxy queue is full ({PROXY_QUEUE_CAPACITY} jobs pending); try again shortly"
                )))
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.jobs.remove(&id);
                Err(EngineError::BackendFailure(
                    "proxy worker is no longer running".to_string(),
                ))
            }
        }
    }

    /// Proxy file for a completed source, if one is kept.
    pub fn proxy_for(&self, source: &Path) -> Option<PathBuf> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .records
            .get(source)
            .map(|record| record.proxy_path.clone())
    }

    /// Last transcode failure reason for a source, if any.
    pub fn last_error(&self, source: &Path) -> Option<String> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.errors.get(source).cloned()
    }

    /// Accounted bytes of completed proxies currently kept.
    pub fn disk_usage_bytes(&self) -> u64 {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.total_bytes
    }

    /// Change the disk cap (Settings → Proxy disk cap), evicting
    /// oldest proxies immediately if the new cap is exceeded.
    pub fn set_cap_bytes(&self, cap_bytes: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.cap_bytes = cap_bytes;
        enforce_cap(&mut guard);
    }
}

impl Drop for ProxyManager {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        // Cancel every job BEFORE joining: the worker may be blocked
        // inside a long transcode, and conforming transcoders poll
        // `job.cancel` and abort promptly. Without this the join
        // would wait out the full transcode on shutdown.
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            for (job, state) in guard.jobs.values_mut() {
                job.cancel.store(true, Ordering::Relaxed);
                if matches!(state, ProxyJobState::Queued) {
                    *state = ProxyJobState::Cancelled;
                }
            }
        }
        self.tx.take();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct FinishGuard(Arc<AtomicBool>);

    impl Drop for FinishGuard {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    struct FakeTranscoder {
        delay: Duration,
        fail: bool,
        size: u64,
        ran: AtomicUsize,
        finished: Arc<AtomicBool>,
    }

    impl FakeTranscoder {
        fn new(delay_ms: u64, fail: bool, size: u64) -> Self {
            FakeTranscoder {
                delay: Duration::from_millis(delay_ms),
                fail,
                size,
                ran: AtomicUsize::new(0),
                finished: Arc::new(AtomicBool::new(false)),
            }
        }
    }

    impl ProxyTranscoder for FakeTranscoder {
        fn run(&self, job: &ProxyJob) -> Result<u64, String> {
            let _guard = FinishGuard(Arc::clone(&self.finished));
            self.ran.fetch_add(1, Ordering::Relaxed);
            let deadline = std::time::Instant::now() + self.delay;
            while std::time::Instant::now() < deadline {
                if job.cancel.load(Ordering::Relaxed) {
                    return Err("cancelled".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if self.fail {
                return Err("fake transcode failure".to_string());
            }
            std::fs::write(&job.dest, vec![0u8; self.size as usize])
                .map_err(|err| err.to_string())?;
            Ok(self.size)
        }
    }

    fn test_source(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vicut-proxy-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.mp4");
        std::fs::write(&source, b"not a real video").unwrap();
        source
    }

    fn cleanup(source: &Path) {
        if let Some(dir) = source.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn wait_until<F: FnMut() -> bool>(mut cond: F) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if cond() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn enqueue_completes_and_records_proxy() {
        let source = test_source("complete");
        let manager = ProxyManager::new(1_000_000, Arc::new(FakeTranscoder::new(20, false, 1234)));
        manager.enqueue(&source, 640).unwrap();
        assert!(
            wait_until(|| manager.proxy_for(&source).is_some()),
            "proxy must complete and be recorded"
        );
        let proxy = manager.proxy_for(&source).expect("ready proxy recorded");
        assert_eq!(std::fs::metadata(&proxy).unwrap().len(), 1234);
        assert_eq!(manager.disk_usage_bytes(), 1234);
        assert_eq!(manager.last_error(&source), None);
        drop(manager);
        cleanup(&source);
    }

    #[test]
    fn drop_cancels_running_transcode_promptly() {
        let source = test_source("cancel");
        let fake = Arc::new(FakeTranscoder::new(30_000, false, 10));
        let manager = ProxyManager::new(1_000_000, fake.clone());
        manager.enqueue(&source, 640).unwrap();
        assert!(
            wait_until(|| fake.ran.load(Ordering::Relaxed) >= 1),
            "job must be running before shutdown"
        );
        // Shutdown must cancel cooperatively, not wait out the 30s
        // transcode: Drop sets job.cancel, the fake polls it.
        let started = std::time::Instant::now();
        drop(manager);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "drop must not wait out the transcode (took {:?})",
            started.elapsed()
        );
        assert!(
            fake.finished.load(Ordering::Relaxed),
            "transcoder observed cancel"
        );
        let dest = proxy_path_for(&source, 640, Revision(1));
        assert!(!dest.exists(), "cancelled job must not produce a proxy");
        cleanup(&source);
    }

    #[test]
    fn failure_records_actionable_reason() {
        let source = test_source("fail");
        let manager = ProxyManager::new(1_000_000, Arc::new(FakeTranscoder::new(10, true, 10)));
        manager.enqueue(&source, 640).unwrap();
        assert!(
            wait_until(|| manager
                .last_error(&source)
                .is_some_and(|e| e.contains("fake transcode failure"))),
            "failure reason must be recorded for the source"
        );
        assert!(manager.proxy_for(&source).is_none());
        drop(manager);
        cleanup(&source);
    }

    #[test]
    fn cap_evicts_oldest_proxy_and_its_file() {
        let first = test_source("cap1");
        let second = test_source("cap2");
        let manager = ProxyManager::new(100, Arc::new(FakeTranscoder::new(10, false, 80)));
        manager.enqueue(&first, 640).unwrap();
        assert!(
            wait_until(|| manager.proxy_for(&first).is_some()),
            "first proxy must complete"
        );
        let first_proxy = manager.proxy_for(&first).unwrap();
        assert!(first_proxy.exists());
        manager.enqueue(&second, 640).unwrap();
        assert!(
            wait_until(|| manager.proxy_for(&second).is_some()),
            "second proxy must complete"
        );
        assert!(
            manager.disk_usage_bytes() <= 100,
            "cap must hold, usage {}",
            manager.disk_usage_bytes()
        );
        assert!(manager.proxy_for(&first).is_none(), "oldest evicted");
        assert!(!first_proxy.exists(), "evicted proxy file removed");
        assert!(manager.proxy_for(&second).is_some());
        drop(manager);
        cleanup(&first);
        cleanup(&second);
    }

    #[test]
    fn queue_full_is_a_typed_error() {
        let source = test_source("full");
        let manager =
            ProxyManager::new(10_000_000, Arc::new(FakeTranscoder::new(1_500, false, 10)));
        let mut accepted = 0usize;
        let mut rejected = 0usize;
        for _ in 0..80 {
            match manager.enqueue(&source, 640) {
                Ok(_) => accepted += 1,
                Err(EngineError::BackendFailure(reason)) => {
                    rejected += 1;
                    assert!(reason.contains("queue is full"), "{reason}");
                }
                Err(other) => panic!("expected BackendFailure, got {other:?}"),
            }
        }
        assert!(rejected >= 1, "bounded queue must reject overflow");
        assert!(
            accepted <= PROXY_QUEUE_CAPACITY + 1,
            "one running + {PROXY_QUEUE_CAPACITY} queued at most, got {accepted}"
        );
        drop(manager);
        cleanup(&source);
    }

    #[test]
    fn missing_source_is_a_typed_error() {
        let manager = ProxyManager::new(1_000, Arc::new(FakeTranscoder::new(0, false, 10)));
        let missing = std::env::temp_dir().join("vicut-proxy-no-such-source.mp4");
        match manager.enqueue(&missing, 640) {
            Err(EngineError::BackendFailure(reason)) => {
                assert!(reason.contains("not a file"), "{reason}")
            }
            Err(other) => panic!("expected BackendFailure, got {other:?}"),
            Ok(id) => panic!("missing source must not enqueue, got job {id}"),
        }
    }

    #[test]
    fn proxy_path_layout_is_sibling_vicut_proxies_dir() {
        let path = proxy_path_for(Path::new("/media/clip.mp4"), 640, Revision(3));
        assert!(path.ends_with("clip_640p_g3.mp4"), "{}", path.display());
        assert!(
            path.to_string_lossy().contains(".vicut-proxies"),
            "{}",
            path.display()
        );
    }
}
