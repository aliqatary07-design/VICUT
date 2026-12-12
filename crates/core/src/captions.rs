//! Phase 3 + Mission 21 — project-level captions, mirroring
//! `apps/web/src/lib/editor/captions.ts`.
//!
//! Mission 21 additions: robust SRT/VTT import/export (BOM/CRLF tolerant,
//! NOTE/STYLE skipped, cue settings tolerated, `<...>` tags stripped) plus
//! round-trip guarantees through the plain-text subset.

use crate::text::strip_caption_tags;
use crate::time::{MediaTime, TICKS_PER_SECOND};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptionError {
    EmptyText,
    TooLong,
    InvalidRange,
    BadTimestamp(String),
    NoCues,
    MissingHeader,
    BlockWithoutTiming,
}

impl core::fmt::Display for CaptionError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::EmptyText => write!(f, "caption text must not be empty"),
            Self::TooLong => write!(f, "caption too long (500 max)"),
            Self::InvalidRange => write!(f, "cue end must be after start"),
            Self::BadTimestamp(s) => write!(f, "bad timestamp: {s}"),
            Self::NoCues => write!(f, "no cues found"),
            Self::MissingHeader => write!(f, "missing WEBVTT header"),
            Self::BlockWithoutTiming => write!(f, "block without timing"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionCue {
    pub id: String,
    pub start: MediaTime,
    pub end: MediaTime,
    pub text: String,
}

impl CaptionCue {
    pub fn new(
        id: impl Into<String>,
        start: MediaTime,
        end: MediaTime,
        text: impl Into<String>,
    ) -> Result<Self, CaptionError> {
        let text = text.into().replace('\r', "").trim().to_string();
        if text.is_empty() {
            return Err(CaptionError::EmptyText);
        }
        if text.len() > 500 {
            return Err(CaptionError::TooLong);
        }
        if start.as_ticks() < 0 || end.as_ticks() <= start.as_ticks() {
            return Err(CaptionError::InvalidRange);
        }
        Ok(Self {
            id: id.into(),
            start,
            end,
            text,
        })
    }
}

/// Cues visible at absolute `at` ticks.
#[must_use]
pub fn cues_at<'a>(cues: &'a [CaptionCue], at: MediaTime) -> Vec<&'a CaptionCue> {
    cues.iter()
        .filter(|c| at.as_ticks() >= c.start.as_ticks() && at.as_ticks() < c.end.as_ticks())
        .collect()
}

// ---- SRT / VTT ---------------------------------------------------------------

fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

fn parse_timestamp(raw: &str) -> Result<MediaTime, CaptionError> {
    let t = raw.trim();
    // Long form HH:MM:SS,mmm/.mmm, else short MM:SS,mmm/.mmm.
    fn parts(t: &str) -> Option<(i64, i64, i64, i64)> {
        let (clock, ms_part) = if let Some(i) = t.rfind(',') {
            (&t[..i], &t[i + 1..])
        } else if let Some(i) = t.rfind('.') {
            (&t[..i], &t[i + 1..])
        } else {
            return None;
        };
        if ms_part.len() > 3 || ms_part.is_empty() || !ms_part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let ms_padded: i64 = match ms_part.len() {
            1 => ms_part.parse::<i64>().ok()? * 100,
            2 => ms_part.parse::<i64>().ok()? * 10,
            _ => ms_part.parse::<i64>().ok()?,
        };
        let fields: Vec<&str> = clock.split(':').collect();
        let (h, m, s) = match fields.len() {
            3 => (
                fields[0].parse::<i64>().ok()?,
                fields[1].parse::<i64>().ok()?,
                fields[2].parse::<i64>().ok()?,
            ),
            2 => (
                0,
                fields[0].parse::<i64>().ok()?,
                fields[1].parse::<i64>().ok()?,
            ),
            _ => return None,
        };
        if !(0..=59).contains(&m) || !(0..=59).contains(&s) || h < 0 {
            return None;
        }
        Some((h, m, s, ms_padded))
    }
    match parts(t) {
        Some((h, m, s, ms)) => {
            let total_ms = h * 3_600_000 + m * 60_000 + s * 1_000 + ms;
            Ok(MediaTime::from_ticks(
                (total_ms * TICKS_PER_SECOND / 1000) as i64,
            ))
        }
        None => Err(CaptionError::BadTimestamp(raw.to_string())),
    }
}

fn format_timestamp(ticks: MediaTime, sep: char) -> String {
    let ms_total = (ticks.as_ticks().max(0) * 1000 / TICKS_PER_SECOND).max(0);
    let h = ms_total / 3_600_000;
    let m = (ms_total % 3_600_000) / 60_000;
    let s = (ms_total % 60_000) / 1000;
    let ms = ms_total % 1000;
    format!("{h:02}:{m:02}:{s:02}{sep}{ms:03}")
}

fn split_timing_line(line: &str) -> Result<(String, String), CaptionError> {
    let idx = line.find("-->").ok_or(CaptionError::BlockWithoutTiming)?;
    let raw_start = line[..idx]
        .trim()
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    let after = line[idx + 3..].trim();
    let raw_end = after.split_whitespace().next().unwrap_or("").to_string();
    if raw_start.is_empty() || raw_end.is_empty() {
        return Err(CaptionError::BlockWithoutTiming);
    }
    Ok((raw_start, raw_end))
}

fn split_blocks(text: &str) -> Vec<String> {
    let owned = text.replace('\r', "");
    let clean = strip_bom(&owned);
    clean
        .split("\n\n")
        .map(|b| {
            let mut lines: Vec<&str> = b.split('\n').collect();
            while let Some(first) = lines.first() {
                if first.trim().is_empty() {
                    lines.remove(0);
                } else {
                    break;
                }
            }
            while let Some(last) = lines.last() {
                if last.trim().is_empty() {
                    lines.pop();
                } else {
                    break;
                }
            }
            lines.join("\n")
        })
        .filter(|b| !b.trim().is_empty())
        .collect()
}

/// Parse `.srt` content (BOM/CRLF tolerant, tags stripped).
pub fn parse_srt(text: &str) -> Result<Vec<CaptionCue>, CaptionError> {
    let mut cues = Vec::new();
    for (i, block) in split_blocks(text).iter().enumerate() {
        let lines: Vec<&str> = block.split('\n').collect();
        let time_idx = lines
            .iter()
            .position(|l| l.contains("-->"))
            .ok_or(CaptionError::BlockWithoutTiming)?;
        let (raw_start, raw_end) = split_timing_line(lines[time_idx])?;
        let payload = strip_caption_tags(&lines[time_idx + 1..].join("\n"));
        if payload.is_empty() {
            return Err(CaptionError::EmptyText);
        }
        let cue = CaptionCue::new(
            format!("cue_{i}"),
            parse_timestamp(&raw_start)?,
            parse_timestamp(&raw_end)?,
            payload,
        )?;
        cues.push(cue);
    }
    if cues.is_empty() {
        return Err(CaptionError::NoCues);
    }
    cues.sort_by_key(|c| c.start.as_ticks());
    Ok(cues)
}

/// Parse `.vtt` content (header required, NOTE/STYLE skipped, tags stripped).
pub fn parse_vtt(text: &str) -> Result<Vec<CaptionCue>, CaptionError> {
    let clean = text.replace('\r', "");
    let trimmed = strip_bom(&clean).trim_start().to_string();
    if !trimmed.starts_with("WEBVTT") {
        return Err(CaptionError::MissingHeader);
    }
    let body_start = clean.find("\n\n").map(|i| i + 2).unwrap_or(clean.len());
    let body = clean[body_start..].trim().to_string();
    if body.is_empty() {
        return Err(CaptionError::NoCues);
    }
    let mut cues = Vec::new();
    for block in split_blocks(&body) {
        let lines: Vec<&str> = block.split('\n').collect();
        let head = lines.first().map(|s| s.trim()).unwrap_or("");
        if head.starts_with("NOTE") || *head == *"STYLE" || *head == *"REGION" {
            continue;
        }
        if head.starts_with("STYLE") || head.starts_with("REGION") {
            continue;
        }
        let Some(time_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let (raw_start, raw_end) = split_timing_line(lines[time_idx])?;
        let payload = strip_caption_tags(&lines[time_idx + 1..].join("\n"));
        if payload.is_empty() {
            continue;
        }
        let cue = CaptionCue::new(
            format!("cue_{}", cues.len()),
            parse_timestamp(&raw_start)?,
            parse_timestamp(&raw_end)?,
            payload,
        )?;
        cues.push(cue);
    }
    if cues.is_empty() {
        return Err(CaptionError::NoCues);
    }
    cues.sort_by_key(|c| c.start.as_ticks());
    Ok(cues)
}

#[must_use]
pub fn serialize_srt(cues: &[CaptionCue]) -> String {
    let mut sorted = cues.to_vec();
    sorted.sort_by_key(|c| c.start.as_ticks());
    let mut out = String::new();
    for (i, c) in sorted.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            format_timestamp(c.start, ','),
            format_timestamp(c.end, ','),
            c.text
        ));
    }
    out
}

#[must_use]
pub fn serialize_vtt(cues: &[CaptionCue]) -> String {
    let mut sorted = cues.to_vec();
    sorted.sort_by_key(|c| c.start.as_ticks());
    let mut out = "WEBVTT\n\n".to_string();
    for c in &sorted {
        out.push_str(&format!(
            "{} --> {}\n{}\n\n",
            format_timestamp(c.start, '.'),
            format_timestamp(c.end, '.'),
            c.text
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_cues_and_hit_tests() {
        assert_eq!(
            CaptionCue::new("a", MediaTime::from_ticks(5), MediaTime::from_ticks(5), "x"),
            Err(CaptionError::InvalidRange)
        );
        assert_eq!(
            CaptionCue::new(
                "a",
                MediaTime::from_ticks(0),
                MediaTime::from_ticks(10),
                "  "
            ),
            Err(CaptionError::EmptyText)
        );
        let cue = CaptionCue::new(
            "a",
            MediaTime::from_ticks(0),
            MediaTime::from_ticks(10),
            "Hi",
        )
        .unwrap();
        assert_eq!(cues_at(&[cue], MediaTime::from_ticks(5)).len(), 1);
        assert!(cues_at(&[], MediaTime::from_ticks(5)).is_empty());
    }

    #[test]
    fn srt_round_trip() {
        let srt =
            "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nWorld\n";
        let cues = parse_srt(srt).unwrap();
        assert_eq!(cues.len(), 2);
        let back = serialize_srt(&cues);
        let again = parse_srt(&back).unwrap();
        assert_eq!(again.len(), 2);
        assert_eq!(again[0].text, "Hello");
        assert_eq!(again[0].start, cues[0].start);
    }

    #[test]
    fn vtt_skips_note_style_and_strips_tags() {
        let vtt = "WEBVTT\n\nNOTE comment\n\nSTYLE\n::cue { color: white }\n\n00:00:01.000 --> 00:00:02.000 align:center\n<i>Hi</i>\n";
        let cues = parse_vtt(vtt).unwrap();
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "Hi");
        let back = serialize_vtt(&cues);
        assert!(back.starts_with("WEBVTT"));
        let again = parse_vtt(&back).unwrap();
        assert_eq!(again[0].text, "Hi");
    }
}
