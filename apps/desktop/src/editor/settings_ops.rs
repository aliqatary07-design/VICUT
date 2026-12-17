use super::*;

/// PowerShell-driven engine bootstrap (Windows-only): download the BtbN
/// static ffmpeg zip, extract `ffmpeg.exe`, and install it to
/// `%LOCALAPPDATA%\VICUT\bin\ffmpeg.exe`, where discovery finds it.
/// Blocking — call only from a background executor.
#[cfg(windows)]
fn download_ffmpeg_windows() -> Result<(), String> {
    use std::process::Stdio;
    let script = "$ErrorActionPreference='Stop'; \
        $dst=Join-Path $env:LOCALAPPDATA 'VICUT\\bin'; \
        New-Item -ItemType Directory -Force -Path $dst | Out-Null; \
        $zip=Join-Path $env:TEMP 'vicut-ffmpeg.zip'; \
        Invoke-WebRequest -Uri 'https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip' -OutFile $zip; \
        $tmp=Join-Path $env:TEMP 'vicut-ffmpeg-extract'; \
        if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }; \
        Expand-Archive -Force -Path $zip -DestinationPath $tmp; \
        $ff=(Get-ChildItem -Recurse -Filter ffmpeg.exe $tmp | Select-Object -First 1).FullName; \
        if (-not $ff) { throw 'ffmpeg.exe not found in downloaded archive' }; \
        Copy-Item -Force $ff (Join-Path $dst 'ffmpeg.exe'); \
        Write-Output 'ok'";
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("could not start PowerShell: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("unknown error");
        Err(last.trim().to_string())
    }
}

impl EditorState {
    /// Probe `ffmpeg -version` in the background and publish the result to
    /// `ffmpeg_status` (Engine tab + missing-engine banner). Never blocks
    /// the UI.
    pub fn check_ffmpeg(&mut self, cx: &mut Context<Self>) {
        let override_path = if self.settings.ffmpeg_path.trim().is_empty() {
            None
        } else {
            Some(PathBuf::from(&self.settings.ffmpeg_path))
        };
        let bg = cx.background_executor().spawn(async move {
            MediaBinaries::discover_with_override(override_path.as_deref())
                .and_then(|bins| vicut_media::ffmpeg_version(&bins))
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = bg.await;
            weak.update(cx, |e, _cx| {
                match result {
                    Ok(version) => e.ffmpeg_status = format!("FFmpeg {version}"),
                    Err(message) => {
                        // Re-show the banner whenever detection fails anew.
                        e.ffmpeg_banner_dismissed = false;
                        e.ffmpeg_status =
                            format!("FFmpeg not found: {message} — see Settings > Engine");
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Download a static `ffmpeg.exe` into `%LOCALAPPDATA%\VICUT\bin`
    /// (slim-build bootstrap; discovery checks that cache right after the
    /// exe sidecar). Runs off the UI thread; the outcome lands on the
    /// status line, and success re-runs FFmpeg detection.
    pub fn download_ffmpeg(&mut self, cx: &mut Context<Self>) {
        if self.engine_download_pending {
            self.status = "FFmpeg engine download already in progress…".to_string();
            return;
        }
        #[cfg(not(windows))]
        {
            self.status =
                "FFmpeg engine download is Windows-only; install ffmpeg and set VICUT_FFMPEG."
                    .to_string();
            #[allow(unreachable_code)]
            return;
        }
        #[cfg(windows)]
        {
            self.engine_download_pending = true;
            self.status = "Downloading FFmpeg media engine (one-time)…".to_string();
            let bg = cx
                .background_executor()
                .spawn(async move { download_ffmpeg_windows() });
            cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
                let result = bg.await;
                weak.update(cx, |e, cx| {
                    e.engine_download_pending = false;
                    match result {
                        Ok(()) => {
                            e.status = "FFmpeg engine downloaded.".to_string();
                            e.preview_source = None;
                            e.check_ffmpeg(cx);
                        }
                        Err(message) => {
                            e.status = format!(
                                "FFmpeg download failed: {message} — set a path in Settings > Engine."
                            );
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Persist settings, apply the theme, rebuild caches to the new caps,
    /// and re-check FFmpeg. Called by every Settings modal control.
    pub fn apply_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings.save() {
            self.status = "Settings could not be saved to disk.".to_string();
        }
        self.settings.apply_theme();
        self.preview_cache = Arc::new(Mutex::new(BoundedFrameCache::new(
            self.settings.frame_cache_bytes(),
        )));
        self.audio_cache = Arc::new(Mutex::new(AudioCache::new(
            self.settings.audio_cache_bytes(),
        )));
        // The decode source may hold a stale binary path after an override
        // change; recreate it lazily on the next preview request.
        self.preview_source = None;
        // Phase 3: locale switch rebuilds native menus; shortcut preset
        // rebinds its keys (later bindings win; stale preset keys are
        // shadowed with NoAction inside `apply_shortcut_preset`).
        cx.set_menus(crate::build_menus(&self.settings.locale));
        crate::apply_shortcut_preset(cx, &self.settings.shortcut_preset);
        self.bump_rev();
        self.check_ffmpeg(cx);
    }

    /// Drop the cached decode source and playback stream so the next
    /// preview rebuilds them under the current Settings decode engine.
    pub fn reset_decode_engine(&mut self) {
        self.preview_source = None;
        self.video_stream = None;
        self.video_stream_key = None;
        self.decode_engine_active = "—".to_string();
    }

    /// Forget the initialized GPU compositor so the next preview
    /// re-initializes under the current Settings GPU acceleration toggle.
    pub fn reset_gpu_engine(&mut self) {
        self.gpu_compositor = Arc::new(std::sync::OnceLock::new());
        self.gpu_engine_active = "—".to_string();
    }

    /// Push the Settings proxy disk cap into the live proxy manager.
    pub fn set_proxy_cap_bytes(&mut self) {
        if let Some(manager) = &self.proxy_manager {
            manager.set_cap_bytes(self.settings.proxy_cap_bytes());
        }
    }

    // -- crash-recovery journal ---------------------------------------------------

    fn recovery_path(&self) -> PathBuf {
        AppSettings::settings_path()
            .parent()
            .map(|parent| parent.join("recovery.json"))
            .unwrap_or_else(|| PathBuf::from("recovery.json"))
    }

    /// Snapshot the dirty document for crash recovery (best-effort
    /// auxiliary file; failures surface once in the status line).
    pub fn write_recovery_journal(&mut self) {
        if !self.persist_user_state || !self.dirty {
            return;
        }
        let path = self.recovery_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::write(&path, self.to_json()).is_err() {
            self.status = "Crash-recovery journal could not be written.".to_string();
        }
    }

    pub(super) fn clear_recovery_journal(&self) {
        if !self.persist_user_state {
            return;
        }
        // Best-effort: the journal is auxiliary; a failed delete only
        // means a stale snapshot may be offered next launch, where the
        // saved file (if any) still wins via explicit open.
        let _ = std::fs::remove_file(self.recovery_path());
    }

    /// Queue a background proxy transcode for a freshly imported video
    /// asset. Proxies are offline accelerators only — never on the
    /// playback path — and failures surface on the status line.
    pub fn maybe_enqueue_proxy(&mut self, path: &Path) {
        // Already proxied: importing the same file twice must not queue
        // a second transcode. (An in-flight transcode is not deduped
        // here; ProxyManager replaces the record on completion.)
        if self
            .proxy_manager
            .as_ref()
            .is_some_and(|manager| manager.proxy_for(path).is_some())
        {
            return;
        }
        // Surface a previous attempt's failure once per import instead
        // of silently re-queuing behind it.
        let previous_failure = self
            .proxy_manager
            .as_ref()
            .and_then(|manager| manager.last_error(path));
        if let Some(previous) = previous_failure {
            self.status = format!("Previous proxy attempt failed: {previous}");
        }
        if self.proxy_manager.is_none() {
            // Proxies are an optional offline accelerator: without FFmpeg
            // binaries there is nothing to transcode with until the
            // Phase 6 native encoder. Skipping creation silently is
            // correct here — playback is never affected, and claiming
            // "unavailable" on every import would be noise.
            let Ok(bins) = self.media_binaries() else {
                return;
            };
            self.proxy_manager = Some(Arc::new(vicut_media::ProxyManager::new(
                self.settings.proxy_cap_bytes(),
                Arc::new(vicut_media::FfmpegProxyTranscoder::new(bins)),
            )));
        }
        if let Some(manager) = &self.proxy_manager
            && let Err(err) = manager.enqueue(path, 640)
        {
            self.status = format!("Proxy queue: {err}");
        }
    }

    /// Total bytes of completed proxy files under management, if the
    /// proxy feature has been activated (Settings shows the usage).
    pub fn proxy_usage_bytes(&self) -> Option<u64> {
        self.proxy_manager
            .as_ref()
            .map(|manager| manager.disk_usage_bytes())
    }

    /// Autosave when an interval is configured, the document is dirty, and
    /// a file path exists. Failures surface on the status line.
    pub fn maybe_autosave(&mut self) {
        // Recovery journaling runs on a 60s floor even when file
        // autosave is off, so a crash never loses more than a minute.
        let secs = self.settings.autosave_interval_secs;
        let interval = if secs == 0 { 60 } else { secs };
        if self.last_autosave.elapsed().as_secs() < u64::from(interval) {
            return;
        }
        self.last_autosave = Instant::now();
        if self.dirty {
            self.write_recovery_journal();
        }
        if secs != 0
            && self.dirty
            && let Some(path) = self.file_path.clone()
        {
            if let Err(message) = self.save_file(&path) {
                self.status = format!("Autosave failed: {message}");
            }
        }
    }
}
