use super::*;

/// Live MP4 export handle: cancellation flag, progress atomics, and the
/// finished result, shared between the export thread, the UI poller, and
/// the cancel action.
pub(crate) struct ExportState {
    cancel: Arc<AtomicBool>,
    processed_ticks: Arc<AtomicI64>,
    done: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<(), String>>>>,
    encoder_note: Arc<Mutex<Option<String>>>,
    total_ticks: i64,
    output_path: PathBuf,
}

impl EditorState {
    /// Start a background MP4 export to `output` (off the UI thread) with
    /// live status updates from a poller task. Refuses when one is running.
    pub fn start_mp4_export(
        &mut self,
        output: &Path,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.export_state.is_some() {
            return Err(
                "MP4 export already in progress — cancel it before starting another.".to_string(),
            );
        }
        self.export_outcome = None;
        let font_file = self.resolved_text_font();
        let spec = crate::render_plan::build_export_spec(
            &self.project,
            &self.assets,
            &font_file,
            self.export_preset,
            output.to_path_buf(),
        )?;
        let bins = self.media_binaries()?;
        let cancel = Arc::new(AtomicBool::new(false));
        let processed = Arc::new(AtomicI64::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let result: Arc<Mutex<Option<Result<(), String>>>> = Arc::new(Mutex::new(None));
        let encoder_note: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let requested_encoder = self.settings.export_encoder.clone();
        let total_ticks = spec.total_duration_ticks;
        self.export_state = Some(ExportState {
            cancel: Arc::clone(&cancel),
            processed_ticks: Arc::clone(&processed),
            done: Arc::clone(&done),
            result: Arc::clone(&result),
            encoder_note: Arc::clone(&encoder_note),
            total_ticks,
            output_path: output.to_path_buf(),
        });
        self.status = format!("Exporting MP4 to {}…", output.display());
        std::thread::spawn(move || {
            let mut spec = spec;
            // Resolve on this background thread (ffmpeg probe spawn);
            // the note reaches the poller through `encoder_note`.
            if matches!(
                requested_encoder.trim().to_ascii_lowercase().as_str(),
                "auto" | "nvenc" | "qsv" | "amf"
            ) {
                let available = vicut_media::available_hw_video_encoders(&bins);
                let (resolved, note) =
                    vicut_media::resolve_export_video_codec(&requested_encoder, &available);
                spec.settings.video_codec = resolved;
                if let Ok(mut slot) = encoder_note.lock() {
                    *slot = note;
                }
            }
            let outcome = vicut_media::run_export(&bins, &spec, &cancel, |progress| {
                processed.store(progress.processed_ticks, Ordering::Relaxed);
            });
            let mapped = outcome.map_err(|err| {
                if matches!(err, vicut_media::MediaError::Cancelled) {
                    "cancelled".to_string()
                } else {
                    err.to_string()
                }
            });
            if let Ok(mut slot) = result.lock() {
                *slot = Some(mapped);
            }
            done.store(true, Ordering::Relaxed);
        });
        cx.spawn(async move |weak: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let snapshot = weak.update(cx, |editor, _cx| {
                    editor.export_state.as_ref().map(|handle| {
                        (
                            handle.done.load(Ordering::Relaxed),
                            handle.processed_ticks.load(Ordering::Relaxed),
                            handle.total_ticks,
                        )
                    })
                });
                let Ok(Some((is_done, processed_ticks, total))) = snapshot else {
                    break;
                };
                if !is_done {
                    weak.update(cx, |editor, cx| {
                        if editor.export_state.is_some() {
                            let pct = if total > 0 {
                                (processed_ticks as f64 / total as f64 * 100.0).clamp(0.0, 100.0)
                            } else {
                                0.0
                            };
                            editor.status = format!("Exporting MP4… {pct:.0}%");
                            cx.notify();
                        }
                    })
                    .ok();
                } else {
                    weak.update(cx, |editor, cx| {
                        if let Some(handle) = editor.export_state.take() {
                            let outcome =
                                handle.result.lock().ok().and_then(|mut slot| slot.take());
                            editor.export_outcome = Some(match &outcome {
                                Some(Ok(())) => Ok(handle.output_path.clone()),
                                Some(Err(message)) => Err(message.clone()),
                                None => Err("unknown error".to_string()),
                            });
                            let encoder_note = handle
                                .encoder_note
                                .lock()
                                .ok()
                                .and_then(|mut slot| slot.take());
                            editor.status = match outcome {
                                Some(Ok(())) => match &encoder_note {
                                    Some(note) => format!(
                                        "Exported MP4 to {}. ({note})",
                                        handle.output_path.display()
                                    ),
                                    None => {
                                        format!("Exported MP4 to {}.", handle.output_path.display())
                                    }
                                },
                                Some(Err(message)) if message == "cancelled" => {
                                    "MP4 export cancelled.".to_string()
                                }
                                Some(Err(message)) => format!("MP4 export failed: {message}"),
                                None => "MP4 export failed: unknown error".to_string(),
                            };
                            cx.notify();
                        }
                    })
                    .ok();
                    break;
                }
            }
        })
        .detach();
        Ok(())
    }

    /// Ask the running MP4 export (if any) to stop; the poller reports the
    /// outcome and clears the export state.
    /// Fraction (0.0..=1.0) of the running MP4 export, for the header
    /// progress label. `None` when no export is running.
    #[must_use]
    pub fn export_progress_fraction(&self) -> Option<f32> {
        self.export_state.as_ref().map(|state| {
            if state.total_ticks > 0 {
                (state.processed_ticks.load(Ordering::Relaxed) as f64 / state.total_ticks as f64)
                    .clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        })
    }

    /// Output path the Export modal shows/uses: the chosen path when set,
    /// otherwise Settings' default export dir (or the project file's
    /// folder) + `<project name>.mp4`.
    pub fn default_export_output_path(&self) -> PathBuf {
        if let Some(path) = &self.export_output_path {
            return path.clone();
        }
        let dir = if self.settings.default_export_dir.trim().is_empty() {
            crate::dialogs::default_dir(self.file_path.as_deref())
        } else {
            PathBuf::from(&self.settings.default_export_dir)
        };
        dir.join(crate::dialogs::suggested_export_name(
            &self.project.name,
            "mp4",
        ))
    }

    pub fn cancel_export(&mut self) {
        if let Some(handle) = &self.export_state {
            handle.cancel.store(true, Ordering::Relaxed);
            self.status = "Cancelling MP4 export…".to_string();
        }
    }

    #[must_use]
    pub fn render_plan(&self) -> RenderPlan {
        build_render_plan(&self.project)
    }

    #[must_use]
    pub fn export_edl(&self) -> String {
        render_plan_to_edl(&self.render_plan())
    }

    #[must_use]
    pub fn export_plan_json(&self) -> String {
        render_plan_to_json(&self.render_plan())
    }
}
