//! Real MP4 export: a **pure** ffmpeg argv builder plus a runner with live
//! progress, cancellation, and atomic output.
//!
//! The graph is built from plain [`ExportSpec`] data in `i64` ticks — this
//! crate knows nothing about `vicut-core` documents. Callers (desktop/CLI)
//! translate their project/render-plan into a spec, resolving asset ids to
//! paths themselves.
//!
//! Child-process ffmpeg is deliberate (see crate docs): one ffmpeg process
//! owns decoding, filtering, encoding and muxing, so export stays fast and
//! free of C-FFI build friction. Input stream indices are tracked with a
//! dedicated counter — never derived from the argv length, because every
//! `-f lavfi -i …` input occupies several argv slots.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::TICKS_PER_SECOND;
use crate::error::{MediaError, bounded_stderr};
use crate::process::MediaBinaries;
use crate::ticks_to_seconds;

/// Encode settings for the exported MP4.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSettings {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    /// ffmpeg video encoder name, e.g. `"libx264"`.
    pub video_codec: String,
    /// x264/x265 CRF (0–51); only emitted for those encoders.
    pub crf: u8,
    /// Encoder preset, e.g. `"medium"`; only emitted for x264/x265.
    pub preset: String,
    /// ffmpeg audio encoder name, e.g. `"aac"`.
    pub audio_codec: String,
    /// Audio bitrate in kbit/s; 0 omits `-b:a`.
    pub audio_bitrate_kbps: u32,
    pub sample_rate: u32,
}

impl Default for ExportSettings {
    fn default() -> Self {
        ExportSettings {
            width: 1920,
            height: 1080,
            fps_num: 30,
            fps_den: 1,
            video_codec: "libx264".to_string(),
            crf: 20,
            preset: "medium".to_string(),
            audio_codec: "aac".to_string(),
            audio_bitrate_kbps: 192,
            sample_rate: 48_000,
        }
    }
}

/// One video layer instance on the export canvas.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportVideoSegment {
    pub path: PathBuf,
    pub timeline_start_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    /// Playback speed; source consumption is `duration × speed`.
    pub speed: f64,
    /// Layer opacity, 0.0–1.0.
    pub opacity: f32,
    pub fade_in_ticks: i64,
    pub fade_out_ticks: i64,
    /// Lower composites first; higher overlays on top.
    pub z_index: i32,
}

/// One audio instance in the mix.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportAudioSegment {
    pub path: PathBuf,
    pub timeline_start_ticks: i64,
    pub duration_ticks: i64,
    pub source_in_ticks: i64,
    pub speed: f64,
    pub volume: f32,
    pub fade_in_ticks: i64,
    pub fade_out_ticks: i64,
}

/// Everything needed to render one MP4.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSpec {
    pub total_duration_ticks: i64,
    /// Canvas colour as `#RRGGBB` (bare `RRGGBB` also accepted; empty = black).
    pub background_hex: String,
    pub settings: ExportSettings,
    pub video_segments: Vec<ExportVideoSegment>,
    pub audio_segments: Vec<ExportAudioSegment>,
    pub output_path: PathBuf,
}

/// Progress snapshot parsed from ffmpeg's `-progress` stream.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportProgress {
    pub processed_ticks: i64,
    pub total_ticks: i64,
    pub fraction: f32,
    pub fps: Option<f32>,
}

fn invalid_export(reason: impl Into<String>) -> MediaError {
    MediaError::InvalidExport {
        reason: reason.into(),
    }
}

/// Format a tick count as ffmpeg seconds (`1.5`, `0`, `12.25`).
fn fmt_secs(ticks: i64) -> String {
    fmt_secs_f64(ticks_to_seconds(ticks))
}

fn fmt_secs_f64(seconds: f64) -> String {
    if seconds == 0.0 {
        return "0".to_string();
    }
    let s = format!("{seconds:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Format a filter numeric argument without trailing zeros.
fn fmt_num(value: f64) -> String {
    fmt_secs_f64(value)
}

/// `30` for 30/1, `30000/1001` otherwise — ffmpeg rate syntax.
fn fps_rate(settings: &ExportSettings) -> String {
    if settings.fps_den == 1 {
        settings.fps_num.to_string()
    } else {
        format!("{}/{}", settings.fps_num, settings.fps_den)
    }
}

/// Normalise `#RRGGBB` / `RRGGBB` to ffmpeg's `0xRRGGBB`.
fn normalize_background(hex: &str) -> Result<String, MediaError> {
    let raw = hex.trim();
    let digits = raw.strip_prefix('#').unwrap_or(raw);
    if digits.is_empty() {
        return Ok("0x000000".to_string());
    }
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("0x{}", digits.to_ascii_lowercase()))
    } else {
        Err(invalid_export(format!(
            "background_hex must be #RRGGBB, got {hex:?}"
        )))
    }
}

/// Decompose a speed into `atempo` factors, each within ffmpeg's
/// `[0.5, 2.0]` window (powers of two, so the product stays exact).
fn atempo_factors(speed: f64) -> Vec<f64> {
    let mut factors = Vec::new();
    let mut s = speed;
    while s > 2.0 {
        factors.push(2.0);
        s /= 2.0;
    }
    while s < 0.5 {
        factors.push(0.5);
        s /= 0.5;
    }
    factors.push(s);
    factors
}

fn validate_spec(spec: &ExportSpec) -> Result<String, MediaError> {
    if spec.total_duration_ticks <= 0 {
        return Err(invalid_export("total_duration_ticks must be positive"));
    }
    let st = &spec.settings;
    if st.width == 0 || st.height == 0 || st.width % 2 != 0 || st.height % 2 != 0 {
        return Err(invalid_export(format!(
            "width/height must be positive and even, got {}x{}",
            st.width, st.height
        )));
    }
    if st.fps_num == 0 || st.fps_den == 0 {
        return Err(invalid_export("fps_num/fps_den must be positive"));
    }
    if st.crf > 51 {
        return Err(invalid_export(format!("crf must be <= 51, got {}", st.crf)));
    }
    if st.sample_rate == 0 {
        return Err(invalid_export("sample_rate must be positive"));
    }
    let background = normalize_background(&spec.background_hex)?;
    for (i, seg) in spec.video_segments.iter().enumerate() {
        validate_segment(
            &seg.path,
            seg.timeline_start_ticks,
            seg.duration_ticks,
            seg.source_in_ticks,
            seg.speed,
            seg.fade_in_ticks,
            seg.fade_out_ticks,
            spec.total_duration_ticks,
            &format!("video segment {i}"),
        )?;
        if !seg.opacity.is_finite() || !(0.0..=1.0).contains(&seg.opacity) {
            return Err(invalid_export(format!(
                "video segment {i}: opacity must be within 0..=1"
            )));
        }
    }
    for (i, seg) in spec.audio_segments.iter().enumerate() {
        validate_segment(
            &seg.path,
            seg.timeline_start_ticks,
            seg.duration_ticks,
            seg.source_in_ticks,
            seg.speed,
            seg.fade_in_ticks,
            seg.fade_out_ticks,
            spec.total_duration_ticks,
            &format!("audio segment {i}"),
        )?;
        if !seg.volume.is_finite() || seg.volume < 0.0 {
            return Err(invalid_export(format!(
                "audio segment {i}: volume must be finite and >= 0"
            )));
        }
    }
    Ok(background)
}

#[allow(clippy::too_many_arguments)]
fn validate_segment(
    path: &Path,
    timeline_start: i64,
    duration: i64,
    source_in: i64,
    speed: f64,
    fade_in: i64,
    fade_out: i64,
    total: i64,
    what: &str,
) -> Result<(), MediaError> {
    if path.as_os_str().is_empty() {
        return Err(invalid_export(format!("{what}: path is empty")));
    }
    if timeline_start < 0 {
        return Err(invalid_export(format!("{what}: timeline_start_ticks < 0")));
    }
    if timeline_start >= total {
        return Err(invalid_export(format!(
            "{what}: timeline_start_ticks at/past total duration"
        )));
    }
    if duration <= 0 {
        return Err(invalid_export(format!(
            "{what}: duration_ticks must be positive"
        )));
    }
    if source_in < 0 {
        return Err(invalid_export(format!("{what}: source_in_ticks < 0")));
    }
    if !speed.is_finite() || speed <= 0.0 {
        return Err(invalid_export(format!(
            "{what}: speed must be positive and finite"
        )));
    }
    if fade_in < 0 || fade_out < 0 {
        return Err(invalid_export(format!("{what}: fades must be >= 0")));
    }
    Ok(())
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Build the complete ffmpeg argv (without the program name) that renders
/// `spec` to `target_path`. Pure: validation + string building only.
pub fn build_export_args(spec: &ExportSpec, target_path: &Path) -> Result<Vec<String>, MediaError> {
    let background = validate_spec(spec)?;
    let st = &spec.settings;
    let rate = fps_rate(st);
    let total_secs = fmt_secs(spec.total_duration_ticks);

    let mut args: Vec<String> = Vec::new();
    // CRITICAL: stream indices come from this counter, never from args.len()
    // (each lavfi input consumes several argv slots).
    let mut input_index: usize = 0;

    let mut video_inputs: Vec<usize> = Vec::with_capacity(spec.video_segments.len());
    for seg in &spec.video_segments {
        args.push("-i".to_string());
        args.push(path_arg(&seg.path));
        video_inputs.push(input_index);
        input_index += 1;
    }
    let mut audio_inputs: Vec<usize> = Vec::with_capacity(spec.audio_segments.len());
    for seg in &spec.audio_segments {
        args.push("-i".to_string());
        args.push(path_arg(&seg.path));
        audio_inputs.push(input_index);
        input_index += 1;
    }
    let canvas_index = input_index;
    input_index += 1;
    args.push("-f".to_string());
    args.push("lavfi".to_string());
    args.push("-i".to_string());
    args.push(format!(
        "color=c={background}:s={}x{}:r={rate}:d={total_secs}",
        st.width, st.height
    ));
    let silence_index = if spec.audio_segments.is_empty() {
        let idx = input_index;
        input_index += 1;
        args.push("-f".to_string());
        args.push("lavfi".to_string());
        args.push("-i".to_string());
        args.push(format!(
            "anullsrc=channel_layout=stereo:sample_rate={}:d={total_secs}",
            st.sample_rate
        ));
        Some(idx)
    } else {
        None
    };
    let _ = input_index;

    let mut graph: Vec<String> = Vec::new();
    graph.push(format!("[{canvas_index}:v]setpts=PTS-STARTPTS[canvas]"));

    // ---- video segments (processed in input order, composited in z order)
    for (i, seg) in spec.video_segments.iter().enumerate() {
        let idx = video_inputs[i];
        let src_end_secs = fmt_secs_f64(
            (seg.source_in_ticks as f64 + seg.duration_ticks as f64 * seg.speed)
                / TICKS_PER_SECOND as f64,
        );
        let mut chain = format!(
            "[{idx}:v]trim=start={}:end={src_end_secs},setpts=(PTS-STARTPTS)/{}+{}/TB,\
             scale={}:{}:force_original_aspect_ratio=decrease,\
             pad={}:{}:(ow-iw)/2:(oh-ih)/2,fps={rate},format=rgba",
            fmt_secs(seg.source_in_ticks),
            fmt_num(seg.speed),
            fmt_secs(seg.timeline_start_ticks),
            st.width,
            st.height,
            st.width,
            st.height,
        );
        chain = chain.replace('\n', "").replace("             ", "");
        let fade_in = seg.fade_in_ticks.min(seg.duration_ticks);
        if fade_in > 0 {
            chain.push_str(&format!(",fade=t=in:st=0:d={}", fmt_secs(fade_in)));
        }
        let fade_out = seg.fade_out_ticks.min(seg.duration_ticks);
        if fade_out > 0 {
            let st_ticks = (seg.duration_ticks - fade_out).max(0);
            chain.push_str(&format!(
                ",fade=t=out:st={}:d={}",
                fmt_secs(st_ticks),
                fmt_secs(fade_out)
            ));
        }
        if seg.opacity < 1.0 {
            chain.push_str(&format!(
                ",colorchannelmixer=aa={}",
                fmt_num(seg.opacity as f64)
            ));
        }
        chain.push_str(&format!("[vseg{i}]"));
        graph.push(chain);
    }

    // Composite lowest z first onto the canvas.
    let mut order: Vec<usize> = (0..spec.video_segments.len()).collect();
    order.sort_by_key(|&i| (spec.video_segments[i].z_index, i));
    if order.is_empty() {
        graph.push("[canvas]format=yuv420p[vout]".to_string());
    } else {
        let mut prev = "canvas".to_string();
        let last_step = order.len() - 1;
        for (step, &vi) in order.iter().enumerate() {
            if step == last_step {
                graph.push(format!(
                    "[{prev}][vseg{vi}]overlay=0:0:eof_action=pass,format=yuv420p[vout]"
                ));
            } else {
                graph.push(format!(
                    "[{prev}][vseg{vi}]overlay=0:0:eof_action=pass[cmp{step}]"
                ));
                prev = format!("cmp{step}");
            }
        }
    }

    // ---- audio segments
    for (i, seg) in spec.audio_segments.iter().enumerate() {
        let idx = audio_inputs[i];
        let src_end_secs = fmt_secs_f64(
            (seg.source_in_ticks as f64 + seg.duration_ticks as f64 * seg.speed)
                / TICKS_PER_SECOND as f64,
        );
        let mut chain = format!(
            "[{idx}:a]atrim=start={}:end={src_end_secs},asetpts=PTS-STARTPTS",
            fmt_secs(seg.source_in_ticks)
        );
        for factor in atempo_factors(seg.speed) {
            chain.push_str(&format!(",atempo={}", fmt_num(factor)));
        }
        chain.push_str(&format!(",volume={}", fmt_num(seg.volume as f64)));
        let fade_in = seg.fade_in_ticks.min(seg.duration_ticks);
        if fade_in > 0 {
            chain.push_str(&format!(",afade=t=in:st=0:d={}", fmt_secs(fade_in)));
        }
        let fade_out = seg.fade_out_ticks.min(seg.duration_ticks);
        if fade_out > 0 {
            let st_ticks = (seg.duration_ticks - fade_out).max(0);
            chain.push_str(&format!(
                ",afade=t=out:st={}:d={}",
                fmt_secs(st_ticks),
                fmt_secs(fade_out)
            ));
        }
        let delay_ms = (seg.timeline_start_ticks * 1_000 + TICKS_PER_SECOND / 2) / TICKS_PER_SECOND;
        chain.push_str(&format!(",adelay={delay_ms}:all=1"));
        chain.push_str(&format!("[aud{i}]"));
        graph.push(chain);
    }

    let stereo_tail = format!(
        "aresample={},aformat=sample_fmts=fltp:channel_layouts=stereo[aout]",
        st.sample_rate
    );
    match spec.audio_segments.len() {
        0 => {
            graph.push(format!(
                "[{}:a]aformat=sample_fmts=fltp:channel_layouts=stereo[aout]",
                silence_index.expect("silence input allocated when no audio segments")
            ));
        }
        1 => graph.push(format!("[aud0]{stereo_tail}")),
        n => {
            let labels: String = (0..n).map(|i| format!("[aud{i}]")).collect();
            graph.push(format!(
                "{labels}amix=inputs={n}:duration=longest:dropout_transition=0:normalize=0,{stereo_tail}"
            ));
        }
    }

    args.push("-filter_complex".to_string());
    args.push(graph.join(";"));

    args.push("-map".to_string());
    args.push("[vout]".to_string());
    args.push("-map".to_string());
    args.push("[aout]".to_string());
    args.push("-c:v".to_string());
    args.push(st.video_codec.clone());
    if st.video_codec.contains("264") || st.video_codec.contains("265") {
        args.push("-preset".to_string());
        args.push(st.preset.clone());
        args.push("-crf".to_string());
        args.push(st.crf.to_string());
    }
    args.push("-pix_fmt".to_string());
    args.push("yuv420p".to_string());
    args.push("-c:a".to_string());
    args.push(st.audio_codec.clone());
    if st.audio_bitrate_kbps > 0 {
        args.push("-b:a".to_string());
        args.push(format!("{}k", st.audio_bitrate_kbps));
    }
    args.push("-ar".to_string());
    args.push(st.sample_rate.to_string());
    args.push("-t".to_string());
    args.push(total_secs);
    args.push("-movflags".to_string());
    args.push("+faststart".to_string());
    args.push("-progress".to_string());
    args.push("pipe:2".to_string());
    args.push("-nostats".to_string());
    args.push(path_arg(target_path));
    Ok(args)
}

/// Sibling temp path for atomic export: `<stem>.tmp.mp4` next to the output.
fn temp_path_for(output: &Path) -> PathBuf {
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "export".to_string());
    match output.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(format!("{stem}.tmp.mp4")),
        _ => PathBuf::from(format!("{stem}.tmp.mp4")),
    }
}

/// Rename `src` over `dst`, replacing an existing destination (Windows
/// `fs::rename` refuses to overwrite).
fn rename_replace(src: &Path, dst: &Path) -> Result<(), MediaError> {
    match std::fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(first) => {
            if dst.exists() {
                std::fs::remove_file(dst)?;
                std::fs::rename(src, dst).map_err(MediaError::Io)
            } else {
                Err(MediaError::Io(first))
            }
        }
    }
}

fn remove_quietly(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// RAII guard: a still-running ffmpeg child is killed and reaped when the
/// guard drops (cancel, error paths, or panic unwind), so no orphan
/// `ffmpeg.exe` processes survive. Killing an already-exited child is a
/// harmless no-op (`kill` errors are ignored, `wait` returns the status).
struct ChildGuard(std::process::Child);

impl ChildGuard {
    fn kill_and_wait(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.kill_and_wait();
    }
}

/// Progress event parsed from ffmpeg's `-progress pipe:2` stream on the
/// stderr-drain thread.
enum ExportTick {
    Progress { processed: i64, fps: Option<f32> },
    End,
}

/// Render `spec` to `spec.output_path` via a child ffmpeg process.
///
/// Writes `<output stem>.tmp.mp4` beside the destination and atomically
/// renames it into place on success; the temp file is removed on failure
/// or cancellation (checked between stderr lines, `Ordering::Relaxed`).
/// Progress is reported from ffmpeg's `-progress pipe:2` stream.
pub fn run_export(
    bins: &MediaBinaries,
    spec: &ExportSpec,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(ExportProgress),
) -> Result<(), MediaError> {
    let temp = temp_path_for(&spec.output_path);
    let built = build_export_args(spec, &temp)?;
    if let Some(parent) = temp.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(MediaError::Io(e)),
    }

    let mut argv: Vec<OsString> = Vec::with_capacity(built.len() + 2);
    argv.push(OsString::from("-y"));
    argv.push(OsString::from("-nostdin"));
    argv.extend(built.into_iter().map(OsString::from));

    let mut cmd = Command::new(&bins.ffmpeg);
    cmd.args(&argv)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = ChildGuard(cmd.spawn().map_err(|e| MediaError::Spawn {
        tool: "ffmpeg",
        path: bins.ffmpeg.clone(),
        source: e,
    })?);

    if cancel.load(Ordering::Relaxed) {
        child.kill_and_wait();
        remove_quietly(&temp);
        return Err(MediaError::Cancelled);
    }

    let stderr = match child.0.stderr.take() {
        Some(s) => s,
        None => {
            child.kill_and_wait();
            remove_quietly(&temp);
            return Err(MediaError::Io(std::io::Error::new(
                std::io::ErrorKind::Other,
                "ffmpeg stderr was not piped",
            )));
        }
    };

    let total = spec.total_duration_ticks;
    let emit = |processed: i64, fps: Option<f32>, on_progress: &mut dyn FnMut(ExportProgress)| {
        let fraction = if total > 0 {
            ((processed as f64 / total as f64).clamp(0.0, 1.0)) as f32
        } else {
            1.0
        };
        on_progress(ExportProgress {
            processed_ticks: processed,
            total_ticks: total,
            fraction,
            fps,
        });
    };

    // Drain stderr (which also carries `-progress pipe:2`) on a dedicated
    // OS thread: the pipe can never fill and stall ffmpeg, and the main
    // thread below polls the cancel flag on a timeout even if ffmpeg goes
    // quiet. The thread returns the last lines for error diagnostics.
    let (tx, rx) = std::sync::mpsc::channel::<ExportTick>();
    let reader = std::thread::spawn(move || {
        let mut tail: VecDeque<String> = VecDeque::with_capacity(40);
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        let mut processed: i64;
        let mut fps: Option<f32> = None;
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("out_time_us=") {
                if let Ok(us) = rest.trim().parse::<i64>() {
                    processed = us.saturating_mul(TICKS_PER_SECOND) / 1_000_000;
                    if tx.send(ExportTick::Progress { processed, fps }).is_err() {
                        break;
                    }
                }
            } else if let Some(rest) = trimmed.strip_prefix("fps=") {
                if let Ok(v) = rest.trim().parse::<f32>() {
                    fps = Some(v);
                }
            } else if trimmed == "progress=end" {
                processed = total;
                let _ = tx.send(ExportTick::Progress { processed, fps });
                let _ = tx.send(ExportTick::End);
            }
            tail.push_back(line.clone());
            if tail.len() > 40 {
                tail.pop_front();
            }
        }
        tail
    });

    let mut fps: Option<f32> = None;
    let mut end_emitted = false;
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(50)) {
            Ok(ExportTick::Progress {
                processed,
                fps: tick_fps,
            }) => {
                fps = tick_fps.or(fps);
                emit(processed, fps, &mut on_progress);
            }
            Ok(ExportTick::End) => {
                end_emitted = true;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if cancel.load(Ordering::Relaxed) {
            child.kill_and_wait();
            let _ = reader.join();
            remove_quietly(&temp);
            return Err(MediaError::Cancelled);
        }
    }
    let tail = reader.join().unwrap_or_default();

    let status = match child.0.wait() {
        Ok(s) => s,
        Err(e) => {
            remove_quietly(&temp);
            return Err(MediaError::Io(e));
        }
    };
    if !status.success() {
        remove_quietly(&temp);
        return Err(MediaError::CommandFailed {
            tool: "ffmpeg",
            status: status.to_string(),
            stderr: bounded_stderr(&tail.iter().cloned().collect::<Vec<_>>().join("\n")),
        });
    }

    rename_replace(&temp, &spec.output_path).map_err(|e| {
        remove_quietly(&temp);
        e
    })?;
    if !end_emitted {
        emit(total, fps, &mut on_progress);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::probe_media;
    use std::cell::RefCell;
    use std::process::Command;

    const fn sec(s: i64) -> i64 {
        s * TICKS_PER_SECOND
    }

    fn settings() -> ExportSettings {
        ExportSettings {
            width: 64,
            height: 48,
            fps_num: 10,
            fps_den: 1,
            preset: "ultrafast".to_string(),
            ..ExportSettings::default()
        }
    }

    fn video(path: &str, start: i64, dur: i64) -> ExportVideoSegment {
        ExportVideoSegment {
            path: PathBuf::from(path),
            timeline_start_ticks: sec(start),
            duration_ticks: sec(dur),
            source_in_ticks: 0,
            speed: 1.0,
            opacity: 1.0,
            fade_in_ticks: 0,
            fade_out_ticks: 0,
            z_index: 0,
        }
    }

    fn audio(path: &str, start: i64, dur: i64) -> ExportAudioSegment {
        ExportAudioSegment {
            path: PathBuf::from(path),
            timeline_start_ticks: sec(start),
            duration_ticks: sec(dur),
            source_in_ticks: 0,
            speed: 1.0,
            volume: 1.0,
            fade_in_ticks: 0,
            fade_out_ticks: 0,
        }
    }

    fn spec() -> ExportSpec {
        ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#112233".to_string(),
            settings: settings(),
            video_segments: vec![video("a.mp4", 0, 2), video("b.mp4", 2, 2)],
            audio_segments: vec![audio("a.mp4", 0, 2)],
            output_path: PathBuf::from("out.mp4"),
        }
    }

    fn graph_of(args: &[String]) -> &str {
        let pos = args.iter().position(|a| a == "-filter_complex").unwrap();
        &args[pos + 1]
    }

    #[test]
    fn stream_indices_are_tracked_not_argv_positions() {
        let args = build_export_args(&spec(), Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        // 2 video inputs (0,1), 1 audio input (2), canvas lavfi input (3).
        assert!(g.contains("[0:v]trim=start=0:end=2"), "{g}");
        assert!(g.contains("[1:v]trim=start=0:end=2"), "{g}");
        assert!(g.contains("[2:a]atrim=start=0:end=2"), "{g}");
        assert!(g.contains("[3:v]setpts=PTS-STARTPTS[canvas]"), "{g}");
        assert!(
            args.iter()
                .any(|a| a == "color=c=0x112233:s=64x48:r=10:d=4"),
            "canvas lavfi input missing: {args:?}"
        );
        assert!(g.contains("overlay=0:0:eof_action=pass"), "{g}");
        // Output flags.
        let joined = args.join(" ");
        for needle in [
            "-movflags +faststart",
            "-progress pipe:2",
            "-nostats",
            "-pix_fmt yuv420p",
        ] {
            assert!(joined.contains(needle), "missing {needle} in {joined}");
        }
    }

    #[test]
    fn overlays_compose_in_z_order() {
        let mut s = spec();
        s.video_segments[0].z_index = 5; // first input composites LAST (on top)
        let args = build_export_args(&s, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        let first = g.find("[canvas][vseg1]overlay").unwrap();
        let second = g.find("[cmp0][vseg0]overlay").unwrap();
        assert!(first < second, "{g}");
    }

    #[test]
    fn atempo_chains_outside_half_to_double() {
        let mut s = spec();
        s.audio_segments[0].speed = 4.0;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("atempo=2,atempo=2"), "{g}");

        s.audio_segments[0].speed = 0.25;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("atempo=0.5,atempo=0.5"), "{g}");

        s.audio_segments[0].speed = 1.5;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("atempo=1.5"), "{g}");
        assert!(!g.contains("atempo=1.5,atempo"), "{g}");
    }

    #[test]
    fn speed_scales_source_consumption_and_fades_apply() {
        let mut s = spec();
        s.video_segments[0].speed = 2.0;
        s.video_segments[0].source_in_ticks = sec(1);
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("[0:v]trim=start=1:end=5"), "{g}");
        assert!(g.contains("setpts=(PTS-STARTPTS)/2+0/TB"), "{g}");

        let mut s = spec();
        s.video_segments[0].fade_in_ticks = sec(1) / 2;
        s.video_segments[0].fade_out_ticks = sec(1) / 2;
        s.video_segments[0].opacity = 0.5;
        let g = graph_of(&build_export_args(&s, Path::new("out.mp4")).unwrap()).to_string();
        assert!(g.contains("fade=t=in:st=0:d=0.5"), "{g}");
        assert!(g.contains("fade=t=out:st=1.5:d=0.5"), "{g}");
        assert!(g.contains("colorchannelmixer=aa=0.5"), "{g}");
    }

    #[test]
    fn no_audio_segments_uses_silence_canvas() {
        let mut s = spec();
        s.audio_segments.clear();
        let args = build_export_args(&s, Path::new("out.mp4")).unwrap();
        let g = graph_of(&args);
        assert!(
            args.iter()
                .any(|a| a.starts_with("anullsrc=channel_layout=stereo")),
            "silence lavfi input missing: {args:?}"
        );
        assert!(g.contains("[3:a]aformat="), "{g}");
        assert!(!g.contains("amix="), "{g}");
        assert!(g.contains("channel_layouts=stereo[aout]"), "{g}");
    }

    #[test]
    fn validation_rejects_bad_specs() {
        let mut s = spec();
        s.settings.width = 63; // odd
        assert!(matches!(
            build_export_args(&s, Path::new("o.mp4")),
            Err(MediaError::InvalidExport { .. })
        ));

        let mut s = spec();
        s.total_duration_ticks = 0;
        assert!(matches!(
            build_export_args(&s, Path::new("o.mp4")),
            Err(MediaError::InvalidExport { .. })
        ));

        let mut s = spec();
        s.video_segments[0].speed = 0.0;
        assert!(matches!(
            build_export_args(&s, Path::new("o.mp4")),
            Err(MediaError::InvalidExport { .. })
        ));
    }

    fn gen_clip(ffmpeg: &Path, color: &str, tone: u32, dur: i64, size: &str, out: &Path) {
        let status = Command::new(ffmpeg)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={color}:s={size}:r=10:d={dur}"),
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency={tone}:sample_rate=48000:d={dur}"),
                "-map",
                "0:v",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-map",
                "1:a",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(out)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("spawn ffmpeg fixture");
        assert!(status.success(), "fixture generation failed for {out:?}");
    }

    #[test]
    fn end_to_end_export_with_progress_and_probe() {
        let bins = match MediaBinaries::discover() {
            Ok(b) => b,
            Err(_) => return, // no ffmpeg on this machine — skip like other integration tests
        };
        let dir = std::env::temp_dir().join(format!("vicut_export_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.mp4");
        let b = dir.join("b.mp4");
        gen_clip(&bins.ffmpeg, "red", 440, 2, "64x48", &a);
        gen_clip(&bins.ffmpeg, "blue", 660, 2, "48x32", &b);

        let out = dir.join("exported.mp4");
        let mut overlay = video(a.to_str().unwrap(), 1, 1);
        overlay.z_index = 5;
        overlay.opacity = 0.5;
        let sp = ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#000000".to_string(),
            settings: settings(),
            video_segments: vec![
                video(a.to_str().unwrap(), 0, 2),
                video(b.to_str().unwrap(), 2, 2),
                overlay,
            ],
            audio_segments: vec![
                audio(a.to_str().unwrap(), 0, 2),
                audio(b.to_str().unwrap(), 2, 2),
            ],
            output_path: out.clone(),
        };

        let cancel = AtomicBool::new(false);
        let seen: RefCell<Vec<ExportProgress>> = RefCell::new(Vec::new());
        run_export(&bins, &sp, &cancel, |p| seen.borrow_mut().push(p))
            .expect("export should succeed");

        assert!(out.is_file(), "output mp4 missing");
        assert!(!dir.join("exported.tmp.mp4").exists(), "temp file leaked");

        let progress = seen.borrow();
        assert!(!progress.is_empty(), "no progress callbacks fired");
        assert_eq!(progress.last().unwrap().total_ticks, sec(4));
        assert!(
            progress.last().unwrap().fraction >= 0.99,
            "final fraction {:?}",
            progress.last()
        );
        drop(progress);

        let info = probe_media(&bins, &out).expect("probe exported mp4");
        assert!(info.has_video && info.has_audio, "{info:?}");
        assert_eq!((info.width, info.height), (64, 48), "{info:?}");
        assert_eq!(info.video_codec.as_deref(), Some("h264"), "{info:?}");
        assert_eq!(info.audio_codec.as_deref(), Some("aac"), "{info:?}");
        let drift = (info.duration_ticks - sec(4)).abs();
        assert!(
            drift <= sec(4) / 10,
            "duration drift {drift} ticks: {info:?}"
        );

        // Cancellation: pre-set flag -> Cancelled, no output, no temp.
        let out2 = dir.join("cancelled.mp4");
        let mut sp2 = sp.clone();
        sp2.output_path = out2.clone();
        let cancel2 = AtomicBool::new(true);
        let res = run_export(&bins, &sp2, &cancel2, |_| {});
        assert!(matches!(res, Err(MediaError::Cancelled)), "{res:?}");
        assert!(!out2.exists());
        assert!(!dir.join("cancelled.tmp.mp4").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Regression guard for the export hang: a multi-clip video+audio
    /// export must finish (with progress callbacks) inside a hard 20s
    /// timeout — a stalled ffmpeg fails CI immediately instead of hanging.
    #[test]
    fn export_completes_within_hard_timeout() {
        let bins = match MediaBinaries::discover() {
            Ok(b) => b,
            Err(_) => return, // no ffmpeg on this machine — skip
        };
        let dir = std::env::temp_dir().join(format!("vicut_export_timeout_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.mp4");
        let b = dir.join("b.mp4");
        gen_clip(&bins.ffmpeg, "red", 440, 2, "64x48", &a);
        gen_clip(&bins.ffmpeg, "green", 330, 2, "64x48", &b);

        let out = dir.join("timeout.mp4");
        let sp = ExportSpec {
            total_duration_ticks: sec(4),
            background_hex: "#101010".to_string(),
            settings: settings(),
            video_segments: vec![
                video(a.to_str().unwrap(), 0, 2),
                video(b.to_str().unwrap(), 2, 2),
            ],
            audio_segments: vec![
                audio(a.to_str().unwrap(), 0, 2),
                audio(b.to_str().unwrap(), 2, 2),
            ],
            output_path: out.clone(),
        };

        let (tx, rx) = std::sync::mpsc::channel();
        let bins2 = bins.clone();
        let sp2 = sp.clone();
        std::thread::spawn(move || {
            let cancel = AtomicBool::new(false);
            let mut ticks = 0usize;
            let res = run_export(&bins2, &sp2, &cancel, |_p| ticks += 1);
            let _ = tx.send((res, ticks));
        });
        let (res, ticks) = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("export must complete within 20s (no hang)");
        res.expect("timed export should succeed");
        assert!(ticks > 0, "progress callbacks must fire");
        assert!(out.is_file(), "output mp4 missing");
        assert!(!dir.join("timeout.tmp.mp4").exists(), "temp file leaked");

        let info = probe_media(&bins, &out).expect("probe timed export");
        assert!(info.has_video && info.has_audio, "{info:?}");
        let drift = (info.duration_ticks - sec(4)).abs();
        assert!(drift <= sec(4) / 10, "duration drift {drift}: {info:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
