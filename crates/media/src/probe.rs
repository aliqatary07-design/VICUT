//! Media probing.
//!
//! Primary path: `ffprobe -v quiet -print_format json -show_format
//! -show_streams` parsed as JSON.
//!
//! Fallback path: `ffmpeg -hide_banner -i <path>`, parsing the stream
//! summary ffmpeg prints to stderr. This matters in practice: the
//! `ffmpeg-static` npm binary used by this repo's dev fallback ships
//! `ffmpeg.exe` **without** `ffprobe.exe`, and `ffmpeg -i` exits non-zero
//! after printing its summary, so the parser works on the captured text
//! regardless of exit status. If ffprobe exists but fails or returns
//! unparseable output, the fallback is attempted before giving up.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::MediaError;
use crate::process::{MediaBinaries, os_args, push_path, run_for_stdout};
use crate::seconds_to_ticks;

/// Everything the desktop/CLI need to know about a media file, in plain
/// tick/fps-rational terms decoupled from `vicut-core`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub duration_ticks: i64,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub rotation: i32,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub has_video: bool,
    pub has_audio: bool,
    pub channels: u16,
    pub sample_rate: u32,
}

impl Default for MediaInfo {
    fn default() -> Self {
        MediaInfo {
            duration_ticks: 0,
            width: 0,
            height: 0,
            fps_num: 0,
            fps_den: 1,
            rotation: 0,
            video_codec: None,
            audio_codec: None,
            has_video: false,
            has_audio: false,
            channels: 0,
            sample_rate: 0,
        }
    }
}

/// Probe a media file with ffprobe when available, else via ffmpeg.
pub fn probe_media(binaries: &MediaBinaries, path: &Path) -> Result<MediaInfo, MediaError> {
    let mut ffprobe_error: Option<String> = None;

    if let Some(ffprobe) = &binaries.ffprobe {
        match probe_with_ffprobe(ffprobe, path) {
            Ok(info) => return Ok(info),
            Err(e) => ffprobe_error = Some(e.to_string()),
        }
    }

    // Fallback: ffmpeg prints the stream summary to stderr and exits 1.
    let mut args = os_args(&["-hide_banner", "-i"]);
    push_path(&mut args, path);
    let stderr = binaries.ffmpeg_stderr(&args)?;
    match parse_ffmpeg_stderr(&stderr) {
        Ok(info) => Ok(info),
        Err(reason) => {
            let reason = match &ffprobe_error {
                Some(e) => format!("{reason} (ffprobe also failed: {e})"),
                None => reason,
            };
            Err(MediaError::invalid_media(path, reason))
        }
    }
}

fn probe_with_ffprobe(ffprobe: &Path, path: &Path) -> Result<MediaInfo, MediaError> {
    let mut args = os_args(&[
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ]);
    push_path(&mut args, path);
    let stdout = run_for_stdout(ffprobe, "ffprobe", &args)?;
    let text = String::from_utf8_lossy(&stdout);
    parse_ffprobe_output(&text).map_err(|reason| MediaError::ProbeParse {
        path: path.to_path_buf(),
        reason,
    })
}

// ---------------------------------------------------------------------------
// ffprobe JSON parsing
// ---------------------------------------------------------------------------

pub(crate) fn parse_ffprobe_output(text: &str) -> Result<MediaInfo, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
    let mut info = MediaInfo::default();

    if let Some(format) = root.get("format") {
        if let Some(d) = value_as_f64(format.get("duration")) {
            info.duration_ticks = seconds_to_ticks(d);
        }
    }

    let streams = root
        .get("streams")
        .and_then(Value::as_array)
        .ok_or_else(|| "ffprobe output has no `streams` array".to_string())?;

    let mut max_stream_duration = 0.0f64;
    for stream in streams {
        if let Some(d) = value_as_f64(stream.get("duration")) {
            max_stream_duration = max_stream_duration.max(d);
        }
        match stream.get("codec_type").and_then(Value::as_str) {
            Some("video") if !info.has_video => {
                info.has_video = true;
                info.width = value_as_u64(stream.get("width")) as u32;
                info.height = value_as_u64(stream.get("height")) as u32;
                info.video_codec = stream
                    .get("codec_name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                info.fps_num = 0;
                info.fps_den = 1;
                for key in ["avg_frame_rate", "r_frame_rate"] {
                    if let Some(rate) = stream.get(key).and_then(Value::as_str) {
                        if let Some((n, d)) = parse_rate(rate) {
                            info.fps_num = n;
                            info.fps_den = d;
                            break;
                        }
                    }
                }
                info.rotation = stream_rotation(stream);
            }
            Some("audio") if !info.has_audio => {
                info.has_audio = true;
                info.audio_codec = stream
                    .get("codec_name")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                info.channels = value_as_u64(stream.get("channels")) as u16;
                info.sample_rate = value_as_u64(stream.get("sample_rate")) as u32;
            }
            _ => {}
        }
    }

    if info.duration_ticks == 0 && max_stream_duration > 0.0 {
        info.duration_ticks = seconds_to_ticks(max_stream_duration);
    }
    if info.duration_ticks == 0 {
        return Err("ffprobe found streams but no duration".to_string());
    }
    if !info.has_video && !info.has_audio {
        return Err("ffprobe found neither a video nor an audio stream".to_string());
    }
    Ok(info)
}

fn value_as_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn value_as_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

fn value_as_i32(v: &Value) -> Option<i32> {
    match v {
        Value::Number(n) => n.as_i64().map(|x| x as i32),
        Value::String(s) => s.trim().parse::<i32>().ok(),
        _ => None,
    }
}

fn stream_rotation(stream: &Value) -> i32 {
    if let Some(r) = stream
        .get("tags")
        .and_then(|t| t.get("rotation"))
        .and_then(value_as_i32)
    {
        return r;
    }
    if let Some(list) = stream.get("side_data_list").and_then(Value::as_array) {
        for item in list {
            if let Some(r) = item.get("rotation").and_then(value_as_i32) {
                return r;
            }
        }
    }
    0
}

/// `"30000/1001"` → `(30000, 1001)`; `"0/0"`/garbage → `None`.
fn parse_rate(s: &str) -> Option<(u32, u32)> {
    let (n, d) = s.split_once('/')?;
    let num: u32 = n.trim().parse().ok()?;
    let den: u32 = d.trim().parse().ok()?;
    if num == 0 || den == 0 {
        return None;
    }
    Some((num, den))
}

// ---------------------------------------------------------------------------
// ffmpeg -i stderr fallback parsing
// ---------------------------------------------------------------------------

/// Parse the summary printed by `ffmpeg -hide_banner -i <file>` to stderr.
pub fn parse_ffmpeg_stderr(text: &str) -> Result<MediaInfo, String> {
    let mut info = MediaInfo::default();

    for line in text.lines() {
        if info.duration_ticks == 0 {
            if let Some(ticks) = parse_duration_line(line) {
                info.duration_ticks = ticks;
            }
        }
        if line.contains("rotation") {
            if let Some(r) = parse_rotation_line(line) {
                info.rotation = r;
            }
        }
        if !info.has_video && line.contains(": Video: ") {
            let (codec, w, h, fps) = parse_video_line(line);
            info.has_video = true;
            info.video_codec = codec;
            info.width = w;
            info.height = h;
            if let Some((n, d)) = fps {
                info.fps_num = n;
                info.fps_den = d;
            }
        }
        if !info.has_audio && line.contains(": Audio: ") {
            let (codec, rate, channels) = parse_audio_line(line);
            info.has_audio = true;
            info.audio_codec = codec;
            info.sample_rate = rate;
            info.channels = channels;
        }
    }

    if info.duration_ticks == 0 && !info.has_video && !info.has_audio {
        return Err("no Duration line or media streams found in ffmpeg output".to_string());
    }
    if info.duration_ticks == 0 {
        return Err("ffmpeg output has streams but no Duration line".to_string());
    }
    Ok(info)
}

fn parse_duration_line(line: &str) -> Option<i64> {
    let rest = line.split("Duration:").nth(1)?;
    let first = rest.split(',').next()?.trim();
    // HH:MM:SS.cc (hours may have any number of digits)
    let mut parts = first.split(':');
    let h: f64 = parts.next()?.parse().ok()?;
    let m: f64 = parts.next()?.parse().ok()?;
    let s: f64 = parts.next()?.parse().ok()?;
    let seconds = h * 3600.0 + m * 60.0 + s;
    Some(seconds_to_ticks(seconds))
}

fn parse_rotation_line(line: &str) -> Option<i32> {
    let rest = line.split("rotation").nth(1)?;
    let rest = rest.trim_start_matches([':', ' ']);
    rest.split_whitespace().next()?.parse::<i32>().ok()
}

fn first_token_after(line: &str, marker: &str) -> Option<String> {
    let rest = line.split(marker).nth(1)?;
    let token = rest
        .trim()
        .split(|c: char| c.is_whitespace() || c == ',')
        .next()?;
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// Find the first `WxH` pattern with both sides > 0 (skips hex like `0x641E`).
fn scan_dimensions(s: &str) -> (u32, u32) {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i + 1 < bytes.len() && bytes[i] == b'x' && bytes[i + 1].is_ascii_digit() {
                let w: u32 = s[start..i].parse().unwrap_or(0);
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                let h: u32 = s[i + 1..j].parse().unwrap_or(0);
                if w > 0 && h > 0 {
                    return (w, h);
                }
                i = j;
                continue;
            }
        } else {
            i += 1;
        }
    }
    (0, 0)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

fn fps_to_ratio(fps: f64) -> Option<(u32, u32)> {
    if !(fps > 0.0) || !fps.is_finite() {
        return None;
    }
    let num = (fps * 1000.0).round() as u32;
    if num == 0 {
        return None;
    }
    let g = gcd(num, 1000);
    Some((num / g, 1000 / g))
}

/// Extract the numeric value immediately before a word like `fps`/`tbr`
/// in a comma segment: `"… 25 fps"`, `"… 29.97 fps"`.
fn number_before_word(line: &str, word: &str) -> Option<f64> {
    for segment in line.split(',') {
        let seg = segment.trim();
        if let Some(head) = seg.strip_suffix(word) {
            let head = head.trim();
            if let Some(last) = head.split_whitespace().last() {
                if let Ok(v) = last.parse::<f64>() {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn parse_video_line(line: &str) -> (Option<String>, u32, u32, Option<(u32, u32)>) {
    let codec = first_token_after(line, ": Video: ");
    let (w, h) = scan_dimensions(line);
    let fps = number_before_word(line, "fps")
        .or_else(|| number_before_word(line, "tbr"))
        .and_then(fps_to_ratio);
    (codec, w, h, fps)
}

fn parse_audio_line(line: &str) -> (Option<String>, u32, u16) {
    let codec = first_token_after(line, ": Audio: ");
    let mut sample_rate = 0u32;
    for segment in line.split(',') {
        let seg = segment.trim();
        if let Some(head) = seg.strip_suffix("Hz") {
            let cleaned: String = head.chars().filter(|c| !c.is_whitespace()).collect();
            if let Ok(v) = cleaned.parse::<u32>() {
                sample_rate = v;
            }
        }
    }
    let channels = channel_layout(line);
    (codec, sample_rate, channels)
}

fn channel_layout(line: &str) -> u16 {
    // Numeric form first: "6 channels", "2 channels".
    if let Some(v) = number_before_word(line, "channels") {
        if v > 0.0 && v < 64.0 {
            return v as u16;
        }
    }
    // ffmpeg layout words, longest/most-specific first. Guard against
    // matching numbers that are part of the codec name by only looking
    // at the portion after the sample-rate "Hz" when present.
    let region = match line.find("Hz") {
        Some(idx) => &line[idx..],
        None => line,
    };
    if region.contains("7.1") {
        8
    } else if region.contains("5.1") {
        6
    } else if region.contains("2.1") {
        3
    } else if region.contains("stereo") {
        2
    } else if region.contains("mono") {
        1
    } else {
        0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::TICKS_PER_SECOND;
    use std::path::PathBuf;
    use std::process::Command as StdCommand;

    const FFMPEG_SAMPLE: &str = "\
ffmpeg version 6.1.1 Copyright (c) 2000-2023 the FFmpeg developers\n\
Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'clip.mp4':\n\
  Metadata:\n\
    major_brand     : isom\n\
  Duration: 00:01:23.45, start: 0.000000, bitrate: 1234 kb/s\n\
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x6400), yuv420p(progressive), 1920x1080 [SAR 1:1 DAR 16:9], 29.97 fps, 29.97 tbr, 90k tbn (default)\n\
    Metadata:\n\
      rotation : -90\n\
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 128 kb/s (default)\n\
";

    #[test]
    fn parses_ffmpeg_stderr_video_and_audio() {
        let info = parse_ffmpeg_stderr(FFMPEG_SAMPLE).unwrap();
        assert_eq!(info.duration_ticks, seconds_to_ticks(83.45));
        assert!(info.has_video);
        assert_eq!(info.video_codec.as_deref(), Some("h264"));
        assert_eq!((info.width, info.height), (1920, 1080));
        assert_eq!((info.fps_num, info.fps_den), (2997, 100));
        assert_eq!(info.rotation, -90);
        assert!(info.has_audio);
        assert_eq!(info.audio_codec.as_deref(), Some("aac"));
        assert_eq!(info.sample_rate, 48000);
        assert_eq!(info.channels, 2);
    }

    #[test]
    fn parses_ffmpeg_stderr_mono_audio_and_integer_fps() {
        let text = FFMPEG_SAMPLE
            .replace("29.97 fps, 29.97 tbr", "25 fps, 25 tbr")
            .replace("48000 Hz, stereo", "44100 Hz, mono")
            .replace("00:01:23.45", "00:00:02.00");
        let info = parse_ffmpeg_stderr(&text).unwrap();
        assert_eq!(info.duration_ticks, 2 * TICKS_PER_SECOND);
        assert_eq!((info.fps_num, info.fps_den), (25, 1));
        assert_eq!(info.channels, 1);
    }

    #[test]
    fn ffmpeg_stderr_without_media_is_an_error() {
        let err = parse_ffmpeg_stderr("ffmpeg version 6.1.1\nUnrecognized option 'x'.\n");
        assert!(err.is_err());
    }

    const FFPROBE_SAMPLE: &str = r#"{
  "streams": [
    {"codec_name": "vp9", "codec_type": "video", "width": 1280, "height": 720,
     "avg_frame_rate": "30000/1001", "r_frame_rate": "30000/1001",
     "tags": {"rotation": "90"}},
    {"codec_name": "opus", "codec_type": "audio", "channels": 2, "sample_rate": "48000"}
  ],
  "format": {"duration": "12.500000"}
}"#;

    #[test]
    fn parses_ffprobe_json() {
        let info = parse_ffprobe_output(FFPROBE_SAMPLE).unwrap();
        assert_eq!(info.duration_ticks, seconds_to_ticks(12.5));
        assert_eq!((info.width, info.height), (1280, 720));
        assert_eq!((info.fps_num, info.fps_den), (30000, 1001));
        assert_eq!(info.rotation, 90);
        assert_eq!(info.video_codec.as_deref(), Some("vp9"));
        assert_eq!(info.audio_codec.as_deref(), Some("opus"));
        assert_eq!(info.channels, 2);
        assert_eq!(info.sample_rate, 48000);
    }

    /// Integration: generate a real clip with the locally available ffmpeg
    /// and probe it. Skipped (passes trivially) when no ffmpeg is found.
    #[test]
    fn probes_generated_clip_via_fallback_or_ffprobe() {
        let Some((binaries, path)) = generated_fixture("probe") else {
            return;
        };
        let info = probe_media(&binaries, &path).unwrap();
        assert!(info.has_video, "expected video stream: {info:?}");
        assert!(info.has_audio, "expected audio stream: {info:?}");
        assert_eq!((info.width, info.height), (64, 48));
        assert_eq!(info.video_codec.as_deref(), Some("h264"));
        let two_secs = 2 * TICKS_PER_SECOND;
        assert!(
            (two_secs - 24_000..two_secs + 24_000).contains(&info.duration_ticks),
            "duration {} ticks not within 0.2s of 2s",
            info.duration_ticks
        );
        assert!(info.sample_rate > 0);
        let _ = std::fs::remove_file(&path);
    }

    pub(crate) fn generated_fixture(test_name: &str) -> Option<(MediaBinaries, PathBuf)> {
        let binaries = MediaBinaries::discover().ok()?;
        let dir =
            std::env::temp_dir().join(format!("vicut-media-{test_name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("fixture.mp4");
        let mut args = os_args(&[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=64x48:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ]);
        push_path(&mut args, &path);
        let output = StdCommand::new(&binaries.ffmpeg)
            .args(&args)
            .output()
            .ok()?;
        if !output.status.success() || !path.is_file() {
            return None;
        }
        Some((binaries, path))
    }
}
