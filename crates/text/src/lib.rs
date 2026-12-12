//! `vicut-text` — V2 text engine crate.
//!
//! Phase 0 ships paragraph-direction detection for Arabic/RTL + English
//! text over the `vicut-core` text model. This is the first contract the
//! Phase 5 shaping/rasterization pipeline consumes: a `vicut-gpu` text
//! layer's pixel-identical (preview == export) rendering starts from
//! knowing whether the paragraph is RTL or LTR.
//!
//! Honest scope: direction detection skips neutral characters (digits,
//! spaces, punctuation) and takes the first strong character, mirroring
//! the Unicode first-strong rule. Full BiDi reordering, Arabic ligature/
//! harakat shaping (HarfBuzz / `cosmic-text` / DirectWrite) and glyph
//! rasterization are Phase 5 — nothing here claims to shape text yet.

use vicut_core::{TextStyle, validate_text_style};

/// Paragraph direction of a text run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextDirection {
    Ltr,
    Rtl,
}

/// True for characters in the Arabic blocks (letters, presentation forms).
fn is_arabic_char(c: char) -> bool {
    matches!(c as u32,
        0x0600..=0x06FF      // Arabic
        | 0x0750..=0x077F    // Arabic Supplement
        | 0x0870..=0x08FF    // Arabic Extended-B + Extended-A (incl. U+0890–U+089F marks)
        | 0xFB50..=0xFDFF    // Arabic Presentation Forms-A
        | 0xFE70..=0xFEFF    // Arabic Presentation Forms-B
    )
}

/// True for a Hebrew-block character (letters and presentation forms).
fn is_hebrew_char(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x05FF | 0xFB1D..=0xFB4F)
}

/// True for combining marks inside the Arabic/Hebrew blocks: every
/// general-category Mn range in those blocks (Unicode 14 enumeration
/// plus the Unicode 16 additions U+0897–U+089F, cross-checked against
/// rustc 1.99 `char::is_alphabetic`, whose Other_Alphabetic property
/// includes many Mn vowel signs such as U+0653, U+05C1, U+08D4 and
/// U+FB1E), plus tatweel U+0640. Marks are weak for UAX #9 first-strong
/// purposes and must be skipped, never counted as strong letters.
/// NOTE: hand enumeration drifts as Unicode/rustc advance — re-verify
/// this list (exhaustive alphabetic × category cross-check) whenever
/// the toolchain's Unicode version changes.
fn is_weak_mark(cp: u32) -> bool {
    matches!(cp,
        0x0640                     // tatweel (Lm, neutral here)
        | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5 | 0x05C7 // Hebrew points
        | 0xFB1E                                                  // Hebrew presentation-form point
        | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670                            // Arabic signs/harakat
        | 0x06D6..=0x06DC | 0x06DF..=0x06E4 | 0x06E7..=0x06E8 | 0x06EA..=0x06ED // Arabic marks
        | 0x0897..=0x089F | 0x08CA..=0x08E1 | 0x08E3..=0x08FF                  // Extended-A/B marks
    )
}

/// True for a character in a dedicated combining-mark block (entirely
/// Mn/Me ranges by block design); these are never strong letters.
fn is_combining_block_char(cp: u32) -> bool {
    matches!(cp,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFEFF
    )
}

/// True for a character with strong RTL directionality: an Arabic or
/// Hebrew **letter**. Block membership alone is not enough — digits
/// (U+0660–U+0669, U+06F0–U+06F9), the Mn marks in `is_weak_mark` and
/// block punctuation are weak or neutral for UAX #9 first-strong
/// purposes and must be skipped, so digit/mark-led text followed by
/// Latin correctly resolves to LTR.
fn is_rtl_strong(c: char) -> bool {
    if !c.is_alphabetic() || c.is_numeric() || is_weak_mark(c as u32) {
        return false;
    }
    is_arabic_char(c) || is_hebrew_char(c)
}

/// True for a character with strong LTR directionality: a letter
/// outside the Arabic/Hebrew blocks and outside combining-mark blocks.
fn is_ltr_strong(c: char) -> bool {
    if !c.is_alphabetic() || c.is_numeric() {
        return false;
    }
    let cp = c as u32;
    !is_arabic_char(c) && !is_hebrew_char(c) && !is_combining_block_char(cp)
}

/// Direction of the paragraph containing `text`: the first strong
/// character decides; neutrals (digits, spaces, punctuation) are skipped.
/// Empty or all-neutral text defaults to LTR.
#[must_use]
pub fn direction_of(text: &str) -> TextDirection {
    for c in text.chars() {
        if is_rtl_strong(c) {
            return TextDirection::Rtl;
        }
        // Marks/digits inside the Arabic/Hebrew blocks are strong in
        // neither direction (see is_rtl_strong), so a mark-led Arabic
        // word still resolves RTL at its first letter below.
        if is_ltr_strong(c) {
            return TextDirection::Ltr;
        }
    }
    TextDirection::Ltr
}

/// Direction of a core text layer's body.
#[must_use]
pub fn style_direction(style: &TextStyle) -> TextDirection {
    direction_of(&style.text)
}

/// True when a core text style is well-formed enough to enter the
/// rendering pipeline (delegates to `vicut_core::validate_text_style`).
#[must_use]
pub fn is_renderable_style(style: &TextStyle) -> bool {
    validate_text_style(style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_core::title_preset;

    #[test]
    fn arabic_text_is_rtl() {
        assert_eq!(direction_of("مرحبا بالعالم"), TextDirection::Rtl);
        assert_eq!(direction_of("123 مرحبا"), TextDirection::Rtl);
        assert_eq!(direction_of("שלום"), TextDirection::Rtl);
    }

    #[test]
    fn english_and_neutral_text_is_ltr() {
        assert_eq!(direction_of("Hello world"), TextDirection::Ltr);
        assert_eq!(direction_of(""), TextDirection::Ltr);
        assert_eq!(direction_of("123 !?"), TextDirection::Ltr);
    }

    #[test]
    fn digit_and_mark_led_text_is_not_rtl() {
        // Regression (A09): Arabic-Indic digits and harakat are weak/
        // neutral, not strong RTL — first-strong must skip them.
        assert_eq!(direction_of("١٢٣ Hello"), TextDirection::Ltr);
        assert_eq!(direction_of("ًHello"), TextDirection::Ltr);
        assert_eq!(direction_of("ًمرحبا"), TextDirection::Rtl);
        assert_eq!(direction_of("١٢٣ مرحبا"), TextDirection::Rtl);
        // Regression (A09 round 2): Mn marks the round-1 exclusion list
        // missed — U+0653 maddah, U+05C1 Hebrew point, U+08D3/U+08D4
        // Extended-A marks, U+0610 Arabic sign, tatweel — must not
        // decide direction in either script.
        for mark in [
            "\u{0653}", "\u{05C1}", "\u{08D3}", "\u{08D4}", "\u{0610}", "\u{0640}", "\u{FB1E}",
            "\u{0897}",
        ] {
            assert_eq!(
                direction_of(&format!("{mark}Hello")),
                TextDirection::Ltr,
                "mark-led Latin: {mark:?}"
            );
            assert_eq!(
                direction_of(&format!("{mark}مرحبا")),
                TextDirection::Rtl,
                "mark-led Arabic: {mark:?}"
            );
        }
        assert_eq!(direction_of("\u{05C1}שלום"), TextDirection::Rtl);
        // Regression (A09 round 3): Extended-B letters (U+0870–U+088F,
        // Bidi AL) are RTL-strong, not LTR fallthrough.
        assert_eq!(direction_of("\u{0870}مرحبا"), TextDirection::Rtl);
    }

    #[test]
    fn first_strong_character_decides_mixed_text() {
        assert_eq!(direction_of("Hello مرحبا"), TextDirection::Ltr);
        assert_eq!(direction_of("مرحبا Hello"), TextDirection::Rtl);
        assert_eq!(direction_of("... مرحبا"), TextDirection::Rtl);
    }

    #[test]
    fn core_style_direction_and_validity() {
        let mut style = title_preset("عنوان الفيديو");
        assert_eq!(style_direction(&style), TextDirection::Rtl);
        assert!(is_renderable_style(&style));

        style.text = "Video title".to_string();
        assert_eq!(style_direction(&style), TextDirection::Ltr);
        assert!(is_renderable_style(&style));

        style.text = String::new();
        assert!(!is_renderable_style(&style), "empty text must not render");
    }
}
