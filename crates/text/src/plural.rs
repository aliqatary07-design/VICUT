//! Locale-aware pluralization (Unicode CLDR rules for English and Arabic).

use crate::Locale;

/// CLDR plural category for cardinal integers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

/// Classify a non-negative integer into its CLDR plural category for `locale`.
#[must_use]
pub fn plural_category(n: usize, locale: Locale) -> PluralCategory {
    match locale {
        Locale::En => {
            if n == 1 {
                PluralCategory::One
            } else {
                PluralCategory::Other
            }
        }
        Locale::Ar => {
            if n == 0 {
                PluralCategory::Zero
            } else if n == 1 {
                PluralCategory::One
            } else if n == 2 {
                PluralCategory::Two
            } else {
                let mod100 = n % 100;
                if (3..=10).contains(&mod100) {
                    PluralCategory::Few
                } else if (11..=99).contains(&mod100) {
                    PluralCategory::Many
                } else {
                    PluralCategory::Other
                }
            }
        }
    }
}

/// Countable editor nouns with full English and Arabic plural forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CountNoun {
    Clips,
    Tracks,
    Assets,
    Captions,
    Projects,
    Effects,
}

/// Format `count` with the grammatically correct singular/dual/plural form.
#[must_use]
pub fn format_count(noun: CountNoun, count: usize, locale: Locale) -> String {
    let cat = plural_category(count, locale);
    match (locale, noun, cat) {
        // English
        (Locale::En, CountNoun::Clips, PluralCategory::One) => "1 clip".to_string(),
        (Locale::En, CountNoun::Clips, _) => format!("{count} clips"),
        (Locale::En, CountNoun::Tracks, PluralCategory::One) => "1 track".to_string(),
        (Locale::En, CountNoun::Tracks, _) => format!("{count} tracks"),
        (Locale::En, CountNoun::Assets, PluralCategory::One) => "1 asset".to_string(),
        (Locale::En, CountNoun::Assets, _) => format!("{count} assets"),
        (Locale::En, CountNoun::Captions, PluralCategory::One) => "1 caption".to_string(),
        (Locale::En, CountNoun::Captions, _) => format!("{count} captions"),
        (Locale::En, CountNoun::Projects, PluralCategory::One) => "1 project".to_string(),
        (Locale::En, CountNoun::Projects, _) => format!("{count} projects"),
        (Locale::En, CountNoun::Effects, PluralCategory::One) => "1 effect".to_string(),
        (Locale::En, CountNoun::Effects, _) => format!("{count} effects"),

        // Arabic (CLDR 6-form)
        (Locale::Ar, CountNoun::Clips, PluralCategory::Zero) => "لا مقاطع".to_string(),
        (Locale::Ar, CountNoun::Clips, PluralCategory::One) => "مقطع واحد".to_string(),
        (Locale::Ar, CountNoun::Clips, PluralCategory::Two) => "مقطعان".to_string(),
        (Locale::Ar, CountNoun::Clips, PluralCategory::Few) => format!("{count} مقاطع"),
        (Locale::Ar, CountNoun::Clips, PluralCategory::Many) => format!("{count} مقطعاً"),
        (Locale::Ar, CountNoun::Clips, PluralCategory::Other) => format!("{count} مقطع"),

        (Locale::Ar, CountNoun::Tracks, PluralCategory::Zero) => "لا مسارات".to_string(),
        (Locale::Ar, CountNoun::Tracks, PluralCategory::One) => "مسار واحد".to_string(),
        (Locale::Ar, CountNoun::Tracks, PluralCategory::Two) => "مساران".to_string(),
        (Locale::Ar, CountNoun::Tracks, PluralCategory::Few) => format!("{count} مسارات"),
        (Locale::Ar, CountNoun::Tracks, PluralCategory::Many) => format!("{count} مساراً"),
        (Locale::Ar, CountNoun::Tracks, PluralCategory::Other) => format!("{count} مسار"),

        (Locale::Ar, CountNoun::Assets, PluralCategory::Zero) => "لا ملفات".to_string(),
        (Locale::Ar, CountNoun::Assets, PluralCategory::One) => "ملف واحد".to_string(),
        (Locale::Ar, CountNoun::Assets, PluralCategory::Two) => "ملفان".to_string(),
        (Locale::Ar, CountNoun::Assets, PluralCategory::Few) => format!("{count} ملفات"),
        (Locale::Ar, CountNoun::Assets, PluralCategory::Many) => format!("{count} ملفاً"),
        (Locale::Ar, CountNoun::Assets, PluralCategory::Other) => format!("{count} ملف"),

        (Locale::Ar, CountNoun::Captions, PluralCategory::Zero) => "لا ترجمات".to_string(),
        (Locale::Ar, CountNoun::Captions, PluralCategory::One) => "ترجمة واحدة".to_string(),
        (Locale::Ar, CountNoun::Captions, PluralCategory::Two) => "ترجمتان".to_string(),
        (Locale::Ar, CountNoun::Captions, PluralCategory::Few) => format!("{count} ترجمات"),
        (Locale::Ar, CountNoun::Captions, PluralCategory::Many) => format!("{count} ترجمة"),
        (Locale::Ar, CountNoun::Captions, PluralCategory::Other) => format!("{count} ترجمة"),

        (Locale::Ar, CountNoun::Projects, PluralCategory::Zero) => "لا مشاريع".to_string(),
        (Locale::Ar, CountNoun::Projects, PluralCategory::One) => "مشروع واحد".to_string(),
        (Locale::Ar, CountNoun::Projects, PluralCategory::Two) => "مشروعان".to_string(),
        (Locale::Ar, CountNoun::Projects, PluralCategory::Few) => format!("{count} مشاريع"),
        (Locale::Ar, CountNoun::Projects, PluralCategory::Many) => format!("{count} مشروعاً"),
        (Locale::Ar, CountNoun::Projects, PluralCategory::Other) => format!("{count} مشروع"),

        (Locale::Ar, CountNoun::Effects, PluralCategory::Zero) => "لا مؤثرات".to_string(),
        (Locale::Ar, CountNoun::Effects, PluralCategory::One) => "مؤثر واحد".to_string(),
        (Locale::Ar, CountNoun::Effects, PluralCategory::Two) => "مؤثران".to_string(),
        (Locale::Ar, CountNoun::Effects, PluralCategory::Few) => format!("{count} مؤثرات"),
        (Locale::Ar, CountNoun::Effects, PluralCategory::Many) => format!("{count} مؤثراً"),
        (Locale::Ar, CountNoun::Effects, PluralCategory::Other) => format!("{count} مؤثر"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_cldr_plural_categories_cover_all_forms() {
        assert_eq!(plural_category(0, Locale::Ar), PluralCategory::Zero);
        assert_eq!(plural_category(1, Locale::Ar), PluralCategory::One);
        assert_eq!(plural_category(2, Locale::Ar), PluralCategory::Two);
        assert_eq!(plural_category(3, Locale::Ar), PluralCategory::Few);
        assert_eq!(plural_category(10, Locale::Ar), PluralCategory::Few);
        assert_eq!(plural_category(11, Locale::Ar), PluralCategory::Many);
        assert_eq!(plural_category(99, Locale::Ar), PluralCategory::Many);
        assert_eq!(plural_category(100, Locale::Ar), PluralCategory::Other);
        assert_eq!(plural_category(102, Locale::Ar), PluralCategory::Other);
        assert_eq!(plural_category(103, Locale::Ar), PluralCategory::Few);
        assert_eq!(plural_category(111, Locale::Ar), PluralCategory::Many);
    }

    #[test]
    fn format_count_produces_grammatical_strings() {
        assert_eq!(format_count(CountNoun::Clips, 1, Locale::En), "1 clip");
        assert_eq!(format_count(CountNoun::Clips, 5, Locale::En), "5 clips");
        assert_eq!(format_count(CountNoun::Clips, 0, Locale::Ar), "لا مقاطع");
        assert_eq!(format_count(CountNoun::Clips, 1, Locale::Ar), "مقطع واحد");
        assert_eq!(format_count(CountNoun::Clips, 2, Locale::Ar), "مقطعان");
        assert_eq!(format_count(CountNoun::Clips, 5, Locale::Ar), "5 مقاطع");
        assert_eq!(format_count(CountNoun::Clips, 15, Locale::Ar), "15 مقطعاً");
        assert_eq!(format_count(CountNoun::Clips, 100, Locale::Ar), "100 مقطع");
    }
}
