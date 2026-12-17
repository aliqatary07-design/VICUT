//! Pure-Rust Arabic contextual shaping and Lam-Alef ligatures (Phase 5).
//!
//! Maps logical Arabic codepoints (`U+0621..=U+064A` plus `U+0671`) to
//! Unicode Presentation Forms-B (`U+FE80..=U+FEFC`) according to
//! left/right joining context, while keeping harakat/tashkeel transparent
//! so diacritics never break cursive connections.

/// Contextual joining behavior of an Arabic letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JoinType {
    /// Never joins on either side (e.g. Hamza `ء`).
    NonJoining,
    /// Joins only to the preceding (right) letter (e.g. Alef, Dal, Reh, Waw).
    RightJoining,
    /// Joins on both sides (e.g. Beh, Jeem, Seen, Lam, Meem, Yeh).
    DualJoining,
}

#[derive(Clone, Copy, Debug)]
struct GlyphForms {
    isolated: char,
    final_form: char,
    initial: Option<char>,
    medial: Option<char>,
    join_type: JoinType,
}

/// True for Arabic harakat/diacritics and tatweel-independent marks that are
/// transparent during contextual joining analysis.
#[must_use]
pub fn is_arabic_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED
    )
}

fn forms_of(c: char) -> Option<GlyphForms> {
    use JoinType::*;
    let f = match c {
        '\u{0621}' => GlyphForms {
            isolated: '\u{FE80}',
            final_form: '\u{FE80}',
            initial: None,
            medial: None,
            join_type: NonJoining,
        }, // ء
        '\u{0622}' => GlyphForms {
            isolated: '\u{FE81}',
            final_form: '\u{FE82}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // آ
        '\u{0623}' => GlyphForms {
            isolated: '\u{FE83}',
            final_form: '\u{FE84}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // أ
        '\u{0624}' => GlyphForms {
            isolated: '\u{FE85}',
            final_form: '\u{FE86}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // ؤ
        '\u{0625}' => GlyphForms {
            isolated: '\u{FE87}',
            final_form: '\u{FE88}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // إ
        '\u{0626}' => GlyphForms {
            isolated: '\u{FE89}',
            final_form: '\u{FE8A}',
            initial: Some('\u{FE8B}'),
            medial: Some('\u{FE8C}'),
            join_type: DualJoining,
        }, // ئ
        '\u{0627}' => GlyphForms {
            isolated: '\u{FE8D}',
            final_form: '\u{FE8E}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // ا
        '\u{0628}' => GlyphForms {
            isolated: '\u{FE8F}',
            final_form: '\u{FE90}',
            initial: Some('\u{FE91}'),
            medial: Some('\u{FE92}'),
            join_type: DualJoining,
        }, // ب
        '\u{0629}' => GlyphForms {
            isolated: '\u{FE93}',
            final_form: '\u{FE94}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // ة
        '\u{062A}' => GlyphForms {
            isolated: '\u{FE95}',
            final_form: '\u{FE96}',
            initial: Some('\u{FE97}'),
            medial: Some('\u{FE98}'),
            join_type: DualJoining,
        }, // ت
        '\u{062B}' => GlyphForms {
            isolated: '\u{FE99}',
            final_form: '\u{FE9A}',
            initial: Some('\u{FE9B}'),
            medial: Some('\u{FE9C}'),
            join_type: DualJoining,
        }, // ث
        '\u{062C}' => GlyphForms {
            isolated: '\u{FE9D}',
            final_form: '\u{FE9E}',
            initial: Some('\u{FE9F}'),
            medial: Some('\u{FEA0}'),
            join_type: DualJoining,
        }, // ج
        '\u{062D}' => GlyphForms {
            isolated: '\u{FEA1}',
            final_form: '\u{FEA2}',
            initial: Some('\u{FEA3}'),
            medial: Some('\u{FEA4}'),
            join_type: DualJoining,
        }, // ح
        '\u{062E}' => GlyphForms {
            isolated: '\u{FEA5}',
            final_form: '\u{FEA6}',
            initial: Some('\u{FEA7}'),
            medial: Some('\u{FEA8}'),
            join_type: DualJoining,
        }, // خ
        '\u{062F}' => GlyphForms {
            isolated: '\u{FEA9}',
            final_form: '\u{FEAA}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // د
        '\u{0630}' => GlyphForms {
            isolated: '\u{FEAB}',
            final_form: '\u{FEAC}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // ذ
        '\u{0631}' => GlyphForms {
            isolated: '\u{FEAD}',
            final_form: '\u{FEAE}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // ر
        '\u{0632}' => GlyphForms {
            isolated: '\u{FEAF}',
            final_form: '\u{FEB0}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // ز
        '\u{0633}' => GlyphForms {
            isolated: '\u{FEB1}',
            final_form: '\u{FEB2}',
            initial: Some('\u{FEB3}'),
            medial: Some('\u{FEB4}'),
            join_type: DualJoining,
        }, // س
        '\u{0634}' => GlyphForms {
            isolated: '\u{FEB5}',
            final_form: '\u{FEB6}',
            initial: Some('\u{FEB7}'),
            medial: Some('\u{FEB8}'),
            join_type: DualJoining,
        }, // ش
        '\u{0635}' => GlyphForms {
            isolated: '\u{FEB9}',
            final_form: '\u{FEBA}',
            initial: Some('\u{FEBB}'),
            medial: Some('\u{FEBC}'),
            join_type: DualJoining,
        }, // ص
        '\u{0636}' => GlyphForms {
            isolated: '\u{FEBD}',
            final_form: '\u{FEBE}',
            initial: Some('\u{FEBF}'),
            medial: Some('\u{FEC0}'),
            join_type: DualJoining,
        }, // ض
        '\u{0637}' => GlyphForms {
            isolated: '\u{FEC1}',
            final_form: '\u{FEC2}',
            initial: Some('\u{FEC3}'),
            medial: Some('\u{FEC4}'),
            join_type: DualJoining,
        }, // ط
        '\u{0638}' => GlyphForms {
            isolated: '\u{FEC5}',
            final_form: '\u{FEC6}',
            initial: Some('\u{FEC7}'),
            medial: Some('\u{FEC8}'),
            join_type: DualJoining,
        }, // ظ
        '\u{0639}' => GlyphForms {
            isolated: '\u{FEC9}',
            final_form: '\u{FECA}',
            initial: Some('\u{FECB}'),
            medial: Some('\u{FECC}'),
            join_type: DualJoining,
        }, // ع
        '\u{063A}' => GlyphForms {
            isolated: '\u{FECD}',
            final_form: '\u{FECE}',
            initial: Some('\u{FECF}'),
            medial: Some('\u{FED0}'),
            join_type: DualJoining,
        }, // غ
        '\u{0640}' => GlyphForms {
            isolated: '\u{0640}',
            final_form: '\u{0640}',
            initial: Some('\u{0640}'),
            medial: Some('\u{0640}'),
            join_type: DualJoining,
        }, // ـ tatweel
        '\u{0641}' => GlyphForms {
            isolated: '\u{FED1}',
            final_form: '\u{FED2}',
            initial: Some('\u{FED3}'),
            medial: Some('\u{FED4}'),
            join_type: DualJoining,
        }, // ف
        '\u{0642}' => GlyphForms {
            isolated: '\u{FED5}',
            final_form: '\u{FED6}',
            initial: Some('\u{FED7}'),
            medial: Some('\u{FED8}'),
            join_type: DualJoining,
        }, // ق
        '\u{0643}' => GlyphForms {
            isolated: '\u{FED9}',
            final_form: '\u{FEDA}',
            initial: Some('\u{FEDB}'),
            medial: Some('\u{FEDC}'),
            join_type: DualJoining,
        }, // ك
        '\u{0644}' => GlyphForms {
            isolated: '\u{FEDD}',
            final_form: '\u{FEDE}',
            initial: Some('\u{FEDF}'),
            medial: Some('\u{FEE0}'),
            join_type: DualJoining,
        }, // ل
        '\u{0645}' => GlyphForms {
            isolated: '\u{FEE1}',
            final_form: '\u{FEE2}',
            initial: Some('\u{FEE3}'),
            medial: Some('\u{FEE4}'),
            join_type: DualJoining,
        }, // م
        '\u{0646}' => GlyphForms {
            isolated: '\u{FEE5}',
            final_form: '\u{FEE6}',
            initial: Some('\u{FEE7}'),
            medial: Some('\u{FEE8}'),
            join_type: DualJoining,
        }, // ن
        '\u{0647}' => GlyphForms {
            isolated: '\u{FEE9}',
            final_form: '\u{FEEA}',
            initial: Some('\u{FEEB}'),
            medial: Some('\u{FEEC}'),
            join_type: DualJoining,
        }, // ه
        '\u{0648}' => GlyphForms {
            isolated: '\u{FEED}',
            final_form: '\u{FEEE}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // و
        '\u{0649}' => GlyphForms {
            isolated: '\u{FEEF}',
            final_form: '\u{FEF0}',
            initial: None,
            medial: None,
            join_type: RightJoining,
        }, // ى
        '\u{064A}' => GlyphForms {
            isolated: '\u{FEF1}',
            final_form: '\u{FEF2}',
            initial: Some('\u{FEF3}'),
            medial: Some('\u{FEF4}'),
            join_type: DualJoining,
        }, // ي
        _ => return None,
    };
    Some(f)
}

fn lam_alef_ligature(alef: char, join_prev: bool) -> Option<char> {
    match (alef, join_prev) {
        ('\u{0622}', false) => Some('\u{FEF5}'), // ﻵ isolated
        ('\u{0622}', true) => Some('\u{FEF6}'),  // ﻶ final
        ('\u{0623}', false) => Some('\u{FEF7}'), // ﻷ isolated
        ('\u{0623}', true) => Some('\u{FEF8}'),  // ﻸ final
        ('\u{0625}', false) => Some('\u{FEF9}'), // ﻹ isolated
        ('\u{0625}', true) => Some('\u{FEFA}'),  // ﻺ final
        ('\u{0627}', false) => Some('\u{FEFB}'), // ﻻ isolated
        ('\u{0627}', true) => Some('\u{FEFC}'),  // ﻼ final
        _ => None,
    }
}

/// Shape logical Arabic text into Presentation Forms-B with Lam-Alef ligatures.
/// Non-Arabic characters and transparent harakat are preserved in place.
#[must_use]
pub fn shape_arabic(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());

    let prev_base = |idx: usize| -> Option<char> {
        let mut j = idx;
        while j > 0 {
            j -= 1;
            if !is_arabic_mark(chars[j]) {
                return Some(chars[j]);
            }
        }
        None
    };

    let next_base = |idx: usize| -> Option<(usize, char)> {
        let mut j = idx + 1;
        while j < chars.len() {
            if !is_arabic_mark(chars[j]) {
                return Some((j, chars[j]));
            }
            j += 1;
        }
        None
    };

    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_arabic_mark(c) {
            out.push(c);
            i += 1;
            continue;
        }

        let Some(forms) = forms_of(c) else {
            out.push(c);
            i += 1;
            continue;
        };

        let join_prev = prev_base(i)
            .and_then(forms_of)
            .is_some_and(|pf| pf.join_type == JoinType::DualJoining)
            && forms.join_type != JoinType::NonJoining;

        // Check mandatory Lam + Alef ligature (even with harakat between Lam and Alef).
        if c == '\u{0644}'
            && let Some((alef_idx, next_c)) = next_base(i)
            && let Some(lig) = lam_alef_ligature(next_c, join_prev)
        {
            out.push(lig);
            // Preserve any harakat that sat between Lam and Alef.
            for &mark in &chars[(i + 1)..alef_idx] {
                out.push(mark);
            }
            i = alef_idx + 1;
            continue;
        }

        let join_next = next_base(i)
            .and_then(|(_, nc)| forms_of(nc))
            .is_some_and(|nf| nf.join_type != JoinType::NonJoining)
            && forms.join_type == JoinType::DualJoining;

        let shaped = match (join_prev, join_next) {
            (true, true) => forms.medial.unwrap_or(forms.final_form),
            (true, false) => forms.final_form,
            (false, true) => forms.initial.unwrap_or(forms.isolated),
            (false, false) => forms.isolated,
        };
        out.push(shaped);
        i += 1;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_basic_arabic_word_with_initial_medial_final() {
        // كتب -> كـ (initial \u{FEDB}) + ـتـ (medial \u{FE98}) + ـب (final \u{FE90})
        assert_eq!(shape_arabic("كتب"), "\u{FEDB}\u{FE98}\u{FE90}");
    }

    #[test]
    fn right_joining_letters_break_left_connection() {
        // باب -> بـ (initial \u{FE91}) + ـا (final \u{FE8E}) + ب (isolated \u{FE8F})
        assert_eq!(shape_arabic("باب"), "\u{FE91}\u{FE8E}\u{FE8F}");
    }

    #[test]
    fn harakat_do_not_break_joining() {
        // كَتَبَ keeps joining across fatha
        let shaped = shape_arabic("كَتَبَ");
        let base_only: String = shaped.chars().filter(|&c| !is_arabic_mark(c)).collect();
        assert_eq!(base_only, "\u{FEDB}\u{FE98}\u{FE90}");
    }

    #[test]
    fn lam_alef_forms_ligatures() {
        // لا isolated -> \u{FEFB}; بلا -> بـ (initial \u{FE91}) + ـلا (final \u{FEFC})
        assert_eq!(shape_arabic("لا"), "\u{FEFB}");
        assert_eq!(shape_arabic("بلا"), "\u{FE91}\u{FEFC}");
    }
}
