//! Mission 21 — first-class text layers + caption styling,
//! mirroring `apps/web/src/lib/editor/text.ts`.
//!
//! A text layer is a `Clip` with a `TextStyle` payload. Validation is
//! shape-only (ranges, hex colors, non-empty text) so legacy docs without
//! the field pass untouched. Rendering always appends a deterministic
//! fallback stack, so unknown fonts degrade instead of vanishing.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CaptionPlacement {
    #[default]
    Bottom,
    Top,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStroke {
    pub color: String,
    pub width_px: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextShadow {
    pub color: String,
    pub blur_px: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextBackground {
    pub color: String,
    pub padding_px: Option<f32>,
    pub radius_px: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextPosition {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub text: String,
    pub font_family: String,
    pub font_size_px: f32,
    pub font_weight: u16,
    pub align: TextAlign,
    pub color: String,
    pub stroke: Option<TextStroke>,
    pub shadow: Option<TextShadow>,
    pub background: Option<TextBackground>,
    pub position: TextPosition,
    pub anchor: Option<TextPosition>,
    pub max_width_frac: Option<f32>,
    pub line_height: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptionStyle {
    pub font_family: String,
    pub font_size_px: f32,
    pub font_weight: u16,
    pub align: TextAlign,
    pub color: String,
    pub background_color: String,
    pub background_opacity: f32,
    pub stroke: Option<TextStroke>,
    pub shadow: Option<TextShadow>,
    pub placement: CaptionPlacement,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            font_family: "Inter".to_string(),
            font_size_px: 48.0,
            font_weight: 500,
            align: TextAlign::Center,
            color: "#ffffff".to_string(),
            background_color: "#000000".to_string(),
            background_opacity: 0.75,
            stroke: None,
            shadow: None,
            placement: CaptionPlacement::Bottom,
        }
    }
}

fn is_hex_color(s: &str) -> bool {
    if s.len() != 7 || !s.starts_with('#') {
        return false;
    }
    s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn finite_in(v: f32, lo: f32, hi: f32) -> bool {
    v.is_finite() && v >= lo && v <= hi
}

/// Shape validation for a text payload (`false` = invalid).
#[must_use]
pub fn validate_text_style(s: &TextStyle) -> bool {
    let body = s.text.replace('\r', "").trim().to_string();
    if body.is_empty() || s.text.len() > 1000 {
        return false;
    }
    let family = s.font_family.trim();
    if family.is_empty() || family.len() > 80 {
        return false;
    }
    if !finite_in(s.font_size_px, 8.0, 500.0) {
        return false;
    }
    if !(100..=900).contains(&s.font_weight) {
        return false;
    }
    if !is_hex_color(&s.color) {
        return false;
    }
    if let Some(st) = &s.stroke {
        if !is_hex_color(&st.color) || !finite_in(st.width_px, 0.0, 32.0) {
            return false;
        }
    }
    if let Some(sh) = &s.shadow {
        if !is_hex_color(&sh.color)
            || !finite_in(sh.blur_px, 0.0, 64.0)
            || !finite_in(sh.offset_x, -128.0, 128.0)
            || !finite_in(sh.offset_y, -128.0, 128.0)
        {
            return false;
        }
    }
    if let Some(bg) = &s.background {
        if !is_hex_color(&bg.color) {
            return false;
        }
        if let Some(p) = bg.padding_px {
            if !finite_in(p, 0.0, 128.0) {
                return false;
            }
        }
        if let Some(r) = bg.radius_px {
            if !finite_in(r, 0.0, 128.0) {
                return false;
            }
        }
    }
    if !finite_in(s.position.x, 0.0, 1.0) || !finite_in(s.position.y, 0.0, 1.0) {
        return false;
    }
    if let Some(a) = &s.anchor {
        if !finite_in(a.x, 0.0, 1.0) || !finite_in(a.y, 0.0, 1.0) {
            return false;
        }
    }
    if let Some(w) = s.max_width_frac {
        if !finite_in(w, 0.05, 1.0) {
            return false;
        }
    }
    if let Some(lh) = s.line_height {
        if !finite_in(lh, 0.8, 3.0) {
            return false;
        }
    }
    true
}

/// Shape validation for a caption style (`false` = invalid).
#[must_use]
pub fn validate_caption_style(s: &CaptionStyle) -> bool {
    let family = s.font_family.trim();
    if family.is_empty() || family.len() > 80 {
        return false;
    }
    if !finite_in(s.font_size_px, 8.0, 500.0) {
        return false;
    }
    if !(100..=900).contains(&s.font_weight) {
        return false;
    }
    if !is_hex_color(&s.color) || !is_hex_color(&s.background_color) {
        return false;
    }
    if !finite_in(s.background_opacity, 0.0, 1.0) {
        return false;
    }
    if let Some(st) = &s.stroke {
        if !is_hex_color(&st.color) || !finite_in(st.width_px, 0.0, 32.0) {
            return false;
        }
    }
    if let Some(sh) = &s.shadow {
        if !is_hex_color(&sh.color)
            || !finite_in(sh.blur_px, 0.0, 64.0)
            || !finite_in(sh.offset_x, -128.0, 128.0)
            || !finite_in(sh.offset_y, -128.0, 128.0)
        {
            return false;
        }
    }
    true
}

/// Deterministic CSS font stack with graceful fallback.
#[must_use]
pub fn font_family_css(family: &str) -> String {
    let clean = family.trim();
    let clean = if clean.is_empty() { "Inter" } else { clean };
    let quoted = if clean.contains(' ')
        || clean.contains('"')
        || clean.contains('\'')
        || clean.contains(',')
    {
        format!("\"{}\"", clean.replace('"', ""))
    } else {
        clean.to_string()
    };
    format!("{quoted}, system-ui, -apple-system, \"Segoe UI\", Arial, sans-serif")
}

/// Lower-third preset (left-anchored, broadcast-safe).
#[must_use]
pub fn lower_third_preset(text: impl Into<String>) -> TextStyle {
    TextStyle {
        text: text.into(),
        font_family: "Inter".to_string(),
        font_size_px: 56.0,
        font_weight: 700,
        align: TextAlign::Left,
        color: "#ffffff".to_string(),
        stroke: None,
        shadow: Some(TextShadow {
            color: "#000000".to_string(),
            blur_px: 8.0,
            offset_x: 0.0,
            offset_y: 2.0,
        }),
        background: Some(TextBackground {
            color: "#111111".to_string(),
            padding_px: Some(16.0),
            radius_px: Some(8.0),
        }),
        position: TextPosition { x: 0.08, y: 0.78 },
        anchor: Some(TextPosition { x: 0.0, y: 0.5 }),
        max_width_frac: Some(0.6),
        line_height: Some(1.25),
    }
}

/// Title preset — large, centred, top-third card.
#[must_use]
pub fn title_preset(text: impl Into<String>) -> TextStyle {
    TextStyle {
        text: text.into(),
        font_family: "Inter".to_string(),
        font_size_px: 84.0,
        font_weight: 800,
        align: TextAlign::Center,
        color: "#ffffff".to_string(),
        stroke: None,
        shadow: Some(TextShadow {
            color: "#000000".to_string(),
            blur_px: 12.0,
            offset_x: 0.0,
            offset_y: 4.0,
        }),
        background: None,
        position: TextPosition { x: 0.5, y: 0.42 },
        anchor: Some(TextPosition { x: 0.5, y: 0.5 }),
        max_width_frac: Some(0.8),
        line_height: Some(1.2),
    }
}

/// Subtitle preset — bottom-centred caption card.
#[must_use]
pub fn subtitle_preset(text: impl Into<String>) -> TextStyle {
    TextStyle {
        text: text.into(),
        font_family: "Inter".to_string(),
        font_size_px: 44.0,
        font_weight: 600,
        align: TextAlign::Center,
        color: "#ffffff".to_string(),
        stroke: None,
        shadow: Some(TextShadow {
            color: "#000000".to_string(),
            blur_px: 8.0,
            offset_x: 0.0,
            offset_y: 2.0,
        }),
        background: Some(TextBackground {
            color: "#000000".to_string(),
            padding_px: Some(10.0),
            radius_px: Some(6.0),
        }),
        position: TextPosition { x: 0.5, y: 0.88 },
        anchor: Some(TextPosition { x: 0.5, y: 1.0 }),
        max_width_frac: Some(0.9),
        line_height: Some(1.2),
    }
}

/// Strip `<...>` styling tags + VTT entities to plain text.
#[must_use]
pub fn strip_caption_tags(raw: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    for line in raw.replace('\r', "").split('\n') {
        let mut s = line.to_string();
        // Voice + timestamp + generic tags drop out (single-pass, no regex dep).
        loop {
            let Some(start) = s.find('<') else { break };
            let Some(end_rel) = s[start..].find('>') else {
                break;
            };
            let end = start + end_rel;
            s = format!("{}{}", &s[..start], &s[end + 1..]);
            if s.len() > 4000 {
                break;
            }
        }
        s = s
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&apos;", "'");
        out_lines.push(s.trim_end().to_string());
    }
    out_lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> TextStyle {
        lower_third_preset("Hello")
    }

    #[test]
    fn validates_text_and_lower_third() {
        assert!(validate_text_style(&style()));
        let mut bad = style();
        bad.color = "red".to_string();
        assert!(!validate_text_style(&bad));
        let mut bad2 = style();
        bad2.font_size_px = 4.0;
        assert!(!validate_text_style(&bad2));
        let mut empty = style();
        empty.text = "   ".to_string();
        assert!(!validate_text_style(&empty));
    }

    #[test]
    fn validates_caption_style() {
        assert!(validate_caption_style(&CaptionStyle::default()));
        let mut bad = CaptionStyle::default();
        bad.background_opacity = 2.0;
        assert!(!validate_caption_style(&bad));
    }

    #[test]
    fn font_fallback_is_deterministic() {
        assert_eq!(
            font_family_css("Inter"),
            "Inter, system-ui, -apple-system, \"Segoe UI\", Arial, sans-serif"
        );
        assert_eq!(
            font_family_css("My Font"),
            "\"My Font\", system-ui, -apple-system, \"Segoe UI\", Arial, sans-serif"
        );
        // Unknown fonts still get the stack (graceful degradation).
        assert!(font_family_css("NoSuchFontXYZ").contains("system-ui"));
    }

    #[test]
    fn title_and_subtitle_presets_are_valid_and_distinct() {
        let title = title_preset("Opening");
        let subtitle = subtitle_preset("Line one");
        assert!(validate_text_style(&title));
        assert!(validate_text_style(&subtitle));
        assert!(title.font_size_px > subtitle.font_size_px);
        assert_eq!(title.anchor, Some(TextPosition { x: 0.5, y: 0.5 }));
        assert_eq!(subtitle.anchor, Some(TextPosition { x: 0.5, y: 1.0 }));
        assert!(title.background.is_none());
        assert!(subtitle.background.is_some());
    }

    #[test]
    fn strips_tags() {
        assert_eq!(strip_caption_tags("<i>Hello</i>"), "Hello");
        assert_eq!(strip_caption_tags("<v Speaker>Hi</v>"), "Hi");
        assert_eq!(strip_caption_tags("a &amp; b"), "a & b");
    }
}
