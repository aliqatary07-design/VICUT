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
//!
//! Phase 3 adds the bilingual workspace contract: [`Locale`] (En/Ar),
//! the [`StrKey`] string table and [`translate`]. The desktop resolves
//! every chrome label through this table so EN→AR parity is testable
//! here (every key non-empty in both locales); layout mirroring for RTL
//! is a desktop concern driven by [`Locale::direction`].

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

/// UI locale for the bilingual (English/Arabic) workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Locale {
    En,
    Ar,
}

impl Locale {
    /// Both locales, English first.
    pub const ALL: [Locale; 2] = [Locale::En, Locale::Ar];

    /// Paragraph/layout direction implied by the locale.
    #[must_use]
    pub fn direction(self) -> TextDirection {
        match self {
            Locale::En => TextDirection::Ltr,
            Locale::Ar => TextDirection::Rtl,
        }
    }

    /// Stable settings code (`"en"` / `"ar"`).
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::Ar => "ar",
        }
    }

    /// Parse a settings code; unknown codes fall back to English
    /// (the historical workspace default).
    #[must_use]
    pub fn from_code(code: &str) -> Locale {
        match code.trim().to_ascii_lowercase().as_str() {
            "ar" | "arabic" => Locale::Ar,
            _ => Locale::En,
        }
    }
}

/// One chrome string in the bilingual table. Every variant must have a
/// non-empty translation in BOTH locales (parity is test-enforced);
/// the desktop switches labels through [`translate`] live.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StrKey {
    // Menus / file
    File,
    Edit,
    View,
    NewProject,
    OpenProject,
    Save,
    SaveAs,
    Export,
    ImportMedia,
    Undo,
    Redo,
    // Transport / timeline ops
    Play,
    Pause,
    AddMarker,
    NextMarker,
    PrevMarker,
    SplitAtPlayhead,
    DeleteSelected,
    RippleDelete,
    DuplicateClip,
    ZoomIn,
    ZoomOut,
    ToggleSnap,
    ToggleCommandPalette,
    SearchCommands,
    NoResults,
    // Settings tabs + rows
    Settings,
    Appearance,
    Language,
    Shortcuts,
    Media,
    PreviewResolution,
    MediaCache,
    HardwareAcceleration,
    DecodeEngine,
    ProxyDiskCap,
    GpuAcceleration,
    Scopes,
    ActiveDecoder,
    ActiveGpu,
    ProxyCache,
    // Inspector tabs + grade
    VideoTab,
    AudioTab,
    EffectsTab,
    TextTab,
    ProjectTab,
    Exposure,
    Brightness,
    Contrast,
    Saturation,
    Temperature,
    Highlights,
    Shadows,
    Whites,
    Blacks,
    Vibrance,
    Tint,
    ResetAll,
    EffectsLabel,
    // Mask / chroma / LUT
    Mask,
    AddMask,
    RemoveMask,
    Feather,
    Rotation,
    InvertMask,
    NormalMask,
    ChromaKey,
    Similarity,
    Smoothness,
    AddChroma,
    RemoveChroma,
    LutLoad,
    LutClear,
    LutNone,
    // Transform / clip
    PositionX,
    PositionY,
    Scale,
    Opacity,
    Volume,
    Speed,
    TextContent,
    ProjectName,
    MarkerName,
    // Tracks
    AddVideoTrack,
    AddAudioTrack,
    RemoveTrack,
    MoveTrackUp,
    MoveTrackDown,
    Lock,
    Unlock,
    Mute,
    Solo,
    HideTrack,
    // Tools
    ToolSelect,
    ToolRazor,
    ToolRipple,
    ToolRoll,
    ToolSlip,
    ToolSlide,
    SafeArea,
    LinkClips,
    UnlinkClips,
}

impl StrKey {
    /// Every key in the table (for parity tests / palette coverage).
    pub const ALL: &'static [StrKey] = &[
        StrKey::File,
        StrKey::Edit,
        StrKey::View,
        StrKey::NewProject,
        StrKey::OpenProject,
        StrKey::Save,
        StrKey::SaveAs,
        StrKey::Export,
        StrKey::ImportMedia,
        StrKey::Undo,
        StrKey::Redo,
        StrKey::Play,
        StrKey::Pause,
        StrKey::AddMarker,
        StrKey::NextMarker,
        StrKey::PrevMarker,
        StrKey::SplitAtPlayhead,
        StrKey::DeleteSelected,
        StrKey::RippleDelete,
        StrKey::DuplicateClip,
        StrKey::ZoomIn,
        StrKey::ZoomOut,
        StrKey::ToggleSnap,
        StrKey::ToggleCommandPalette,
        StrKey::SearchCommands,
        StrKey::NoResults,
        StrKey::Settings,
        StrKey::Appearance,
        StrKey::Language,
        StrKey::Shortcuts,
        StrKey::Media,
        StrKey::PreviewResolution,
        StrKey::MediaCache,
        StrKey::HardwareAcceleration,
        StrKey::DecodeEngine,
        StrKey::ProxyDiskCap,
        StrKey::GpuAcceleration,
        StrKey::Scopes,
        StrKey::ActiveDecoder,
        StrKey::ActiveGpu,
        StrKey::ProxyCache,
        StrKey::VideoTab,
        StrKey::AudioTab,
        StrKey::EffectsTab,
        StrKey::TextTab,
        StrKey::ProjectTab,
        StrKey::Exposure,
        StrKey::Brightness,
        StrKey::Contrast,
        StrKey::Saturation,
        StrKey::Temperature,
        StrKey::Highlights,
        StrKey::Shadows,
        StrKey::Whites,
        StrKey::Blacks,
        StrKey::Vibrance,
        StrKey::Tint,
        StrKey::ResetAll,
        StrKey::EffectsLabel,
        StrKey::Mask,
        StrKey::AddMask,
        StrKey::RemoveMask,
        StrKey::Feather,
        StrKey::Rotation,
        StrKey::InvertMask,
        StrKey::NormalMask,
        StrKey::ChromaKey,
        StrKey::Similarity,
        StrKey::Smoothness,
        StrKey::AddChroma,
        StrKey::RemoveChroma,
        StrKey::LutLoad,
        StrKey::LutClear,
        StrKey::LutNone,
        StrKey::PositionX,
        StrKey::PositionY,
        StrKey::Scale,
        StrKey::Opacity,
        StrKey::Volume,
        StrKey::Speed,
        StrKey::TextContent,
        StrKey::ProjectName,
        StrKey::MarkerName,
        StrKey::AddVideoTrack,
        StrKey::AddAudioTrack,
        StrKey::RemoveTrack,
        StrKey::MoveTrackUp,
        StrKey::MoveTrackDown,
        StrKey::Lock,
        StrKey::Unlock,
        StrKey::Mute,
        StrKey::Solo,
        StrKey::HideTrack,
        StrKey::ToolSelect,
        StrKey::ToolRazor,
        StrKey::ToolRipple,
        StrKey::ToolRoll,
        StrKey::ToolSlip,
        StrKey::ToolSlide,
        StrKey::SafeArea,
        StrKey::LinkClips,
        StrKey::UnlinkClips,
    ];
}

/// Translate one chrome string. Exhaustive by construction: adding a
/// `StrKey` variant without both arms is a compile error here.
#[must_use]
pub fn translate(key: StrKey, locale: Locale) -> &'static str {
    match locale {
        Locale::En => match key {
            StrKey::File => "File",
            StrKey::Edit => "Edit",
            StrKey::View => "View",
            StrKey::NewProject => "New Project",
            StrKey::OpenProject => "Open Project",
            StrKey::Save => "Save",
            StrKey::SaveAs => "Save As",
            StrKey::Export => "Export",
            StrKey::ImportMedia => "Import Media",
            StrKey::Undo => "Undo",
            StrKey::Redo => "Redo",
            StrKey::Play => "Play",
            StrKey::Pause => "Pause",
            StrKey::AddMarker => "Add Marker",
            StrKey::NextMarker => "Next Marker",
            StrKey::PrevMarker => "Previous Marker",
            StrKey::SplitAtPlayhead => "Split at Playhead",
            StrKey::DeleteSelected => "Delete Selected",
            StrKey::RippleDelete => "Ripple Delete",
            StrKey::DuplicateClip => "Duplicate Clip",
            StrKey::ZoomIn => "Zoom In",
            StrKey::ZoomOut => "Zoom Out",
            StrKey::ToggleSnap => "Toggle Snapping",
            StrKey::ToggleCommandPalette => "Command Palette",
            StrKey::SearchCommands => "Search commands…",
            StrKey::NoResults => "No matching commands",
            StrKey::Settings => "Settings",
            StrKey::Appearance => "Appearance",
            StrKey::Language => "Language",
            StrKey::Shortcuts => "Shortcuts",
            StrKey::Media => "Media",
            StrKey::PreviewResolution => "Preview resolution",
            StrKey::MediaCache => "Media cache",
            StrKey::HardwareAcceleration => "Hardware acceleration",
            StrKey::DecodeEngine => "Decode engine",
            StrKey::ProxyDiskCap => "Proxy disk cap",
            StrKey::GpuAcceleration => "GPU acceleration",
            StrKey::Scopes => "Scopes",
            StrKey::ActiveDecoder => "Active decoder",
            StrKey::ActiveGpu => "Active GPU",
            StrKey::ProxyCache => "Proxy cache",
            StrKey::VideoTab => "Video",
            StrKey::AudioTab => "Audio",
            StrKey::EffectsTab => "Effects",
            StrKey::TextTab => "Text",
            StrKey::ProjectTab => "Project",
            StrKey::Exposure => "Exposure",
            StrKey::Brightness => "Brightness",
            StrKey::Contrast => "Contrast",
            StrKey::Saturation => "Saturation",
            StrKey::Temperature => "Temperature",
            StrKey::Highlights => "Highlights",
            StrKey::Shadows => "Shadows",
            StrKey::Whites => "Whites",
            StrKey::Blacks => "Blacks",
            StrKey::Vibrance => "Vibrance",
            StrKey::Tint => "Tint",
            StrKey::ResetAll => "Reset all",
            StrKey::EffectsLabel => "Effects",
            StrKey::Mask => "Mask",
            StrKey::AddMask => "Add mask",
            StrKey::RemoveMask => "Remove mask",
            StrKey::Feather => "Feather",
            StrKey::Rotation => "Rotation",
            StrKey::InvertMask => "Mask: inverted",
            StrKey::NormalMask => "Mask: normal",
            StrKey::ChromaKey => "Chroma key",
            StrKey::Similarity => "Similarity",
            StrKey::Smoothness => "Smoothness",
            StrKey::AddChroma => "Add chroma key",
            StrKey::RemoveChroma => "Remove chroma key",
            StrKey::LutLoad => "Load .cube…",
            StrKey::LutClear => "Clear LUT",
            StrKey::LutNone => "3D LUT (.cube): none",
            StrKey::PositionX => "Position X",
            StrKey::PositionY => "Position Y",
            StrKey::Scale => "Scale",
            StrKey::Opacity => "Opacity",
            StrKey::Volume => "Volume",
            StrKey::Speed => "Speed",
            StrKey::TextContent => "Text content",
            StrKey::ProjectName => "Project name",
            StrKey::MarkerName => "Marker name",
            StrKey::AddVideoTrack => "Add video track",
            StrKey::AddAudioTrack => "Add audio track",
            StrKey::RemoveTrack => "Remove track",
            StrKey::MoveTrackUp => "Move track up",
            StrKey::MoveTrackDown => "Move track down",
            StrKey::Lock => "Lock",
            StrKey::Unlock => "Unlock",
            StrKey::Mute => "Mute",
            StrKey::Solo => "Solo",
            StrKey::HideTrack => "Hide track",
            StrKey::ToolSelect => "Select",
            StrKey::ToolRazor => "Razor",
            StrKey::ToolRipple => "Ripple",
            StrKey::ToolRoll => "Roll",
            StrKey::ToolSlip => "Slip",
            StrKey::ToolSlide => "Slide",
            StrKey::SafeArea => "Safe area",
            StrKey::LinkClips => "Link clips",
            StrKey::UnlinkClips => "Unlink clips",
        },
        Locale::Ar => match key {
            StrKey::File => "ملف",
            StrKey::Edit => "تحرير",
            StrKey::View => "عرض",
            StrKey::NewProject => "مشروع جديد",
            StrKey::OpenProject => "فتح مشروع",
            StrKey::Save => "حفظ",
            StrKey::SaveAs => "حفظ باسم",
            StrKey::Export => "تصدير",
            StrKey::ImportMedia => "استيراد وسائط",
            StrKey::Undo => "تراجع",
            StrKey::Redo => "إعادة",
            StrKey::Play => "تشغيل",
            StrKey::Pause => "إيقاف مؤقت",
            StrKey::AddMarker => "إضافة علامة",
            StrKey::NextMarker => "العلامة التالية",
            StrKey::PrevMarker => "العلامة السابقة",
            StrKey::SplitAtPlayhead => "تقسيم عند المؤشر",
            StrKey::DeleteSelected => "حذف المحدد",
            StrKey::RippleDelete => "حذف مع إزاحة",
            StrKey::DuplicateClip => "تكرار المقطع",
            StrKey::ZoomIn => "تكبير",
            StrKey::ZoomOut => "تصغير",
            StrKey::ToggleSnap => "تبديل الالتقاط",
            StrKey::ToggleCommandPalette => "لوحة الأوامر",
            StrKey::SearchCommands => "بحث الأوامر…",
            StrKey::NoResults => "لا توجد أوامر مطابقة",
            StrKey::Settings => "الإعدادات",
            StrKey::Appearance => "المظهر",
            StrKey::Language => "اللغة",
            StrKey::Shortcuts => "اختصارات لوحة المفاتيح",
            StrKey::Media => "الوسائط",
            StrKey::PreviewResolution => "دقة المعاينة",
            StrKey::MediaCache => "ذاكرة التخزين المؤقت",
            StrKey::HardwareAcceleration => "تسريع الأجهزة",
            StrKey::DecodeEngine => "محرك فك التشفير",
            StrKey::ProxyDiskCap => "حد قرص الوكيل",
            StrKey::GpuAcceleration => "تسريع GPU",
            StrKey::Scopes => "النطاقات",
            StrKey::ActiveDecoder => "فك التشفير النشط",
            StrKey::ActiveGpu => "GPU النشط",
            StrKey::ProxyCache => "ذاكرة الوكيل",
            StrKey::VideoTab => "فيديو",
            StrKey::AudioTab => "صوت",
            StrKey::EffectsTab => "تأثيرات",
            StrKey::TextTab => "نص",
            StrKey::ProjectTab => "مشروع",
            StrKey::Exposure => "تعريض",
            StrKey::Brightness => "سطوع",
            StrKey::Contrast => "تباين",
            StrKey::Saturation => "تشبع",
            StrKey::Temperature => "حرارة اللون",
            StrKey::Highlights => "إبراز",
            StrKey::Shadows => "ظلال",
            StrKey::Whites => "بياض",
            StrKey::Blacks => "سواد",
            StrKey::Vibrance => "حيوية",
            StrKey::Tint => "صبغة",
            StrKey::ResetAll => "إعادة تعيين الكل",
            StrKey::EffectsLabel => "تأثيرات",
            StrKey::Mask => "قناع",
            StrKey::AddMask => "إضافة قناع",
            StrKey::RemoveMask => "إزالة قناع",
            StrKey::Feather => "تلاشي الحواف",
            StrKey::Rotation => "دوران",
            StrKey::InvertMask => "القناع: معكوس",
            StrKey::NormalMask => "القناع: عادي",
            StrKey::ChromaKey => "مفتاح كروما",
            StrKey::Similarity => "التشابه",
            StrKey::Smoothness => "النعومة",
            StrKey::AddChroma => "إضافة مفتاح كروما",
            StrKey::RemoveChroma => "إزالة مفتاح كروما",
            StrKey::LutLoad => "تحميل LUT…",
            StrKey::LutClear => "مسح LUT",
            StrKey::LutNone => "LUT ثلاثي الأبعاد: لا شيء",
            StrKey::PositionX => "الموضع س",
            StrKey::PositionY => "الموضع ص",
            StrKey::Scale => "مقياس",
            StrKey::Opacity => "عتامة",
            StrKey::Volume => "مستوى الصوت",
            StrKey::Speed => "السرعة",
            StrKey::TextContent => "محتوى النص",
            StrKey::ProjectName => "اسم المشروع",
            StrKey::MarkerName => "اسم العلامة",
            StrKey::AddVideoTrack => "إضافة مسار فيديو",
            StrKey::AddAudioTrack => "إضافة مسار صوت",
            StrKey::RemoveTrack => "إزالة المسار",
            StrKey::MoveTrackUp => "نقل المسار لأعلى",
            StrKey::MoveTrackDown => "نقل المسار لأسفل",
            StrKey::Lock => "قفل",
            StrKey::Unlock => "إلغاء القفل",
            StrKey::Mute => "كتم",
            StrKey::Solo => "منفرد",
            StrKey::HideTrack => "إخفاء المسار",
            StrKey::ToolSelect => "تحديد",
            StrKey::ToolRazor => "شفرة",
            StrKey::ToolRipple => "تموج",
            StrKey::ToolRoll => "تدحرج",
            StrKey::ToolSlip => "انزلاق",
            StrKey::ToolSlide => "إزاحة",
            StrKey::SafeArea => "منطقة آمنة",
            StrKey::LinkClips => "ربط المقاطع",
            StrKey::UnlinkClips => "فك ربط المقاطع",
        },
    }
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

    #[test]
    fn locale_codes_and_direction() {
        assert_eq!(Locale::from_code("en"), Locale::En);
        assert_eq!(Locale::from_code("ar"), Locale::Ar);
        assert_eq!(Locale::from_code("AR"), Locale::Ar);
        assert_eq!(Locale::from_code("xx"), Locale::En);
        assert_eq!(Locale::En.direction(), TextDirection::Ltr);
        assert_eq!(Locale::Ar.direction(), TextDirection::Rtl);
        assert_eq!(Locale::Ar.code(), "ar");
    }

    #[test]
    fn i18n_parity_every_key_nonempty_in_both_locales() {
        // A10 gate: every EN key resolves to a non-empty AR string.
        for key in StrKey::ALL {
            let en = translate(*key, Locale::En);
            let ar = translate(*key, Locale::Ar);
            assert!(!en.trim().is_empty(), "empty EN for {key:?}");
            assert!(!ar.trim().is_empty(), "empty AR for {key:?}");
        }
        // Representative keys genuinely differ (not placeholder copies).
        assert_ne!(
            translate(StrKey::File, Locale::En),
            translate(StrKey::File, Locale::Ar)
        );
        assert_ne!(
            translate(StrKey::Settings, Locale::En),
            translate(StrKey::Settings, Locale::Ar)
        );
        assert_ne!(
            translate(StrKey::Export, Locale::En),
            translate(StrKey::Export, Locale::Ar)
        );
        // Locale strings resolve their own direction.
        assert_eq!(
            direction_of(translate(StrKey::File, Locale::Ar)),
            TextDirection::Rtl
        );
        assert_eq!(
            direction_of(translate(StrKey::File, Locale::En)),
            TextDirection::Ltr
        );
    }
}
