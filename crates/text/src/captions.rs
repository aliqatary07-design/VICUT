//! ASS subtitle round-trip and Arabic caption shaping (Phase 5).

use std::fmt::Write as _;

use vicut_core::{CaptionCue, MediaTime, TICKS_PER_SECOND};

use crate::{TextDirection, direction_of, shape_arabic};

/// Shape caption text if its paragraph direction is RTL, otherwise return as-is.
#[must_use]
pub fn shape_caption_text(text: &str) -> String {
    if direction_of(text) == TextDirection::Rtl {
        shape_arabic(text)
    } else {
        text.to_string()
    }
}

fn format_ass_time(t: MediaTime) -> String {
    let total_cs = (t.as_ticks().max(0) * 100) / TICKS_PER_SECOND;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

fn parse_ass_time(s: &str) -> Option<MediaTime> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: i64 = parts[0].parse().ok()?;
    let m: i64 = parts[1].parse().ok()?;
    let sec_parts: Vec<&str> = parts[2].split('.').collect();
    if sec_parts.len() != 2 {
        return None;
    }
    let sec: i64 = sec_parts[0].parse().ok()?;
    let cs_str = sec_parts[1];
    let cs: i64 = cs_str.parse().ok()?;
    let total_cs = (((h * 60 + m) * 60) + sec) * 100 + cs;
    Some(MediaTime::from_ticks((total_cs * TICKS_PER_SECOND) / 100))
}

/// Serialize `cues` to an Advanced SubStation Alpha (`.ass`) script.
#[must_use]
pub fn serialize_ass(cues: &[CaptionCue], width: u32, height: u32) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "[Script Info]");
    let _ = writeln!(out, "ScriptType: v4.00+");
    let _ = writeln!(out, "PlayResX: {width}");
    let _ = writeln!(out, "PlayResY: {height}");
    let _ = writeln!(out);
    let _ = writeln!(out, "[V4+ Styles]");
    let _ = writeln!(
        out,
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding"
    );
    let _ = writeln!(
        out,
        "Style: Default,Arial,42,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,0,2,20,20,28,1"
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "[Events]");
    let _ = writeln!(
        out,
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text"
    );
    for cue in cues {
        let escaped = cue.text.replace('\n', "\\N");
        let _ = writeln!(
            out,
            "Dialogue: 0,{},{},Default,,0,0,0,,{}",
            format_ass_time(cue.start),
            format_ass_time(cue.end),
            escaped
        );
    }
    out
}

/// Parse `Dialogue:` lines from an `.ass` script into [`CaptionCue`]s.
pub fn parse_ass(text: &str) -> Result<Vec<CaptionCue>, String> {
    let mut cues = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };
        // Dialogue: Layer,Start,End,Style,Name,MarginL,MarginR,MarginV,Effect,Text
        let fields: Vec<&str> = rest.splitn(10, ',').collect();
        if fields.len() < 10 {
            return Err(format!("ASS line {}: expected 10 fields", idx + 1));
        }
        let start = parse_ass_time(fields[1])
            .ok_or_else(|| format!("ASS line {}: invalid start time", idx + 1))?;
        let end = parse_ass_time(fields[2])
            .ok_or_else(|| format!("ASS line {}: invalid end time", idx + 1))?;
        let body = fields[9].replace("\\N", "\n");
        let cue = CaptionCue::new(format!("ass-{}", cues.len() + 1), start, end, body)
            .map_err(|e| format!("ASS line {}: {e}", idx + 1))?;
        cues.push(cue);
    }
    Ok(cues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ass_round_trips_arabic_and_english_cues() {
        let cues = vec![
            CaptionCue::new(
                "c1",
                MediaTime::from_seconds(1.0),
                MediaTime::from_seconds(3.5),
                "مرحبا بالعالم",
            )
            .unwrap(),
            CaptionCue::new(
                "c2",
                MediaTime::from_seconds(4.0),
                MediaTime::from_seconds(6.0),
                "Hello\nWorld",
            )
            .unwrap(),
        ];

        let ass = serialize_ass(&cues, 1920, 1080);
        let parsed = parse_ass(&ass).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].text, "مرحبا بالعالم");
        assert_eq!(parsed[1].text, "Hello\nWorld");
        assert_eq!(parsed[0].start, cues[0].start);
        assert_eq!(parsed[0].end, cues[0].end);
    }

    #[test]
    fn shape_caption_text_shapes_rtl_and_keeps_ltr() {
        assert_eq!(shape_caption_text("Hello"), "Hello");
        assert_ne!(shape_caption_text("كتب"), "كتب");
    }
}
