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

pub mod captions;
pub mod plural;
pub mod shaping;
pub use captions::{parse_ass, serialize_ass, shape_caption_text};
pub use plural::{CountNoun, PluralCategory, format_count, plural_category};
pub use shaping::{is_arabic_mark, shape_arabic};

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
    ExportEncoder,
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
    ScaleX,
    ScaleY,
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
    // Tool status hints
    ToolRazorHint,
    ToolRippleHint,
    ToolRollHint,
    ToolSlipHint,
    ToolSlideHint,
    SafeArea,
    LinkClips,
    UnlinkClips,
    // Shell chrome, menus and shared controls
    Home,
    Transport,
    Stop,
    PrevEdit,
    NextEdit,
    GoToStart,
    GoToEnd,
    Timeline,
    ToggleTimeline,
    ExpandTimeline,
    CollapseTimeline,
    ToggleInspector,
    HideInspector,
    ShowInspector,
    Inspector,
    Hidden,
    Visible,
    Autosave,
    AutosaveOff,
    Cancel,
    Close,
    Change,
    Dismiss,
    On,
    Off,
    Expanded,
    Collapsed,
    Delete,
    Duplicate,
    Rename,
    MoveUp,
    MoveDown,
    LockUnlock,
    MuteUnmute,
    HideShow,
    ShowTrack,
    ToggleTrackVisibility,
    ToggleSafeArea,
    ToggleScopes,
    SettingsSaveFailed,
    DownloadEngine,
    FfmpegNotFound,
    ExportEdl,
    ExportRenderPlan,
    ExportMp4,
    CancelMp4Export,
    // Settings modal
    General,
    Performance,
    Engine,
    Interface,
    CloseSettings,
    DefaultFps,
    DefaultResolution,
    AutosaveInterval,
    SnapToEdges,
    FfmpegOverride,
    AutoDetect,
    TestFfmpeg,
    ClearOverride,
    TextFont,
    NoneFound,
    ClearFontOverride,
    FontHint,
    DownloadMediaEngine,
    Downloading,
    DownloadHint,
    FfmpegHint,
    Theme,
    UiScale,
    ShortcutPreset,
    PaneLayout,
    InspectorPanel,
    LeftAssetRail,
    BrowserView,
    TrackHeight,
    FollowPlayhead,
    Toasts,
    // Home launcher
    NativeVideoEditor,
    StartAProject,
    StartProjectHint,
    ContinueEditing,
    InProgress,
    Recent,
    NoRecentProjects,
    NoRecentHint,
    RemoveRecent,
    QuickActions,
    ImportMediaHint,
    SettingsCardHint,
    // Browser / media library
    Search,
    Transitions,
    Captions,
    Image,
    Missing,
    Probing,
    Relink,
    PlaceOnTimeline,
    RemoveFromBin,
    ImportFilesHint,
    ImportAudioHint,
    Title,
    TitleHint,
    LowerThird,
    LowerThirdHint,
    Subtitle,
    SubtitleHint,
    Fade,
    BlendsOpacity,
    Dissolve,
    CrossfadesBothSides,
    Wipe,
    DirectionalReveal,
    PushesIntoFrame,
    Vivid,
    PunchySaturation,
    WarmPreset,
    GoldenTemperature,
    CoolPreset,
    BlueTemperature,
    CinematicPreset,
    CinematicDesc,
    VintagePreset,
    VintageDesc,
    FadedPreset,
    FadedDesc,
    NoirPreset,
    NoirDesc,
    PastelPreset,
    PastelDesc,
    GoldenHourPreset,
    GoldenHourDesc,
    ArcticPreset,
    ArcticDesc,
    DramaPreset,
    DramaDesc,
    NaturalPreset,
    NaturalDesc,
    ResetGrade,
    BackToNeutral,
    NoCaptionsYet,
    NoCaptionsHint,
    NoMatches,
    NothingMatches,
    NoMediaYet,
    NoAudioYet,
    SwitchToList,
    SwitchToGrid,
    ToggleBrowserView,
    HideLibraryRail,
    ShowLibraryRail,
    ToggleLibraryRail,
    ClearSearch,
    // Preview / transport
    Fit,
    Ready,
    Card,
    Layers,
    Grades,
    NothingUnderPlayhead,
    RenderingPreview,
    RenderingPreviewHint,
    NothingAtPlayhead,
    NothingAtPlayheadHint,
    DecodeFailed,
    SafeAreaGuides,
    SafeAreaGuide,
    ToggleFullscreen,
    Fullscreen,
    PreviewLabel,
    ScopesPanel,
    PreviousFrame,
    NextFrame,
    Loop,
    LoopPlayback,
    NoCaptionsAtPlayhead,
    MissingMedia,
    ReimportToRelink,
    // Inspector
    Overlay,
    Value,
    Clip,
    Transform,
    DeleteClip,
    LinkSelectedClips,
    Unlink,
    Size,
    Cycle,
    Color,
    Box,
    Transition,
    RemoveTransition,
    NoClipSelected,
    SelectClipVideoHint,
    SelectClipEffectsHint,
    SelectClipAudioHint,
    Tracks,
    Fades,
    FadeIn,
    FadeOut,
    CompoundFadesHint,
    Adjust,
    Keyframes,
    ResetField,
    ToggleKeyframe,
    DeleteKeyframe,
    KeyColor,
    InvertMaskToggle,
    ThreeDLut,
    Loaded,
    None,
    Canvas,
    Name,
    Background,
    Gradient,
    Markers,
    NoMarkersYet,
    AddMarkerAtPlayhead,
    DefaultValue,
    ColorIndigo,
    ColorIce,
    ColorAmber,
    ColorBlack,
    // Timeline
    Snapping,
    FitTimeline,
    TimelineIsEmpty,
    TimelineEmptyHint,
    CannotPlaceOnTrack,
    // Export sheet / dialogs
    CloseExport,
    Format,
    Container,
    Resolution,
    Quality,
    RateControl,
    EncoderPreset,
    AudioBitrate,
    ConstantQualityHint,
    Output,
    ChangePath,
    Exporting,
    Completed,
    Cancelled,
    Failed,
    Summary,
    FrameRate,
    Duration,
    ExportingMp4,
    Writing,
    TimelineDuration,
    ExportComplete,
    ExportCancelled,
    ExportFailed,
    CancelExport,
    OpenOutputFolder,
    OpenProjectPrompt,
    RelinkMediaFile,
    UnsavedChanges,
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
        StrKey::ExportEncoder,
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
        StrKey::ScaleX,
        StrKey::ScaleY,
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
        StrKey::ToolRazorHint,
        StrKey::ToolRippleHint,
        StrKey::ToolRollHint,
        StrKey::ToolSlipHint,
        StrKey::ToolSlideHint,
        StrKey::SafeArea,
        StrKey::LinkClips,
        StrKey::UnlinkClips,
        // Shell chrome, menus and shared controls
        StrKey::Home,
        StrKey::Transport,
        StrKey::Stop,
        StrKey::PrevEdit,
        StrKey::NextEdit,
        StrKey::GoToStart,
        StrKey::GoToEnd,
        StrKey::Timeline,
        StrKey::ToggleTimeline,
        StrKey::ExpandTimeline,
        StrKey::CollapseTimeline,
        StrKey::ToggleInspector,
        StrKey::HideInspector,
        StrKey::ShowInspector,
        StrKey::Inspector,
        StrKey::Hidden,
        StrKey::Visible,
        StrKey::Autosave,
        StrKey::AutosaveOff,
        StrKey::Cancel,
        StrKey::Close,
        StrKey::Change,
        StrKey::Dismiss,
        StrKey::On,
        StrKey::Off,
        StrKey::Expanded,
        StrKey::Collapsed,
        StrKey::Delete,
        StrKey::Duplicate,
        StrKey::Rename,
        StrKey::MoveUp,
        StrKey::MoveDown,
        StrKey::LockUnlock,
        StrKey::MuteUnmute,
        StrKey::HideShow,
        StrKey::ShowTrack,
        StrKey::ToggleTrackVisibility,
        StrKey::ToggleSafeArea,
        StrKey::ToggleScopes,
        StrKey::SettingsSaveFailed,
        StrKey::DownloadEngine,
        StrKey::FfmpegNotFound,
        StrKey::ExportEdl,
        StrKey::ExportRenderPlan,
        StrKey::ExportMp4,
        StrKey::CancelMp4Export,
        // Settings modal
        StrKey::General,
        StrKey::Performance,
        StrKey::Engine,
        StrKey::Interface,
        StrKey::CloseSettings,
        StrKey::DefaultFps,
        StrKey::DefaultResolution,
        StrKey::AutosaveInterval,
        StrKey::SnapToEdges,
        StrKey::FfmpegOverride,
        StrKey::AutoDetect,
        StrKey::TestFfmpeg,
        StrKey::ClearOverride,
        StrKey::TextFont,
        StrKey::NoneFound,
        StrKey::ClearFontOverride,
        StrKey::FontHint,
        StrKey::DownloadMediaEngine,
        StrKey::Downloading,
        StrKey::DownloadHint,
        StrKey::FfmpegHint,
        StrKey::Theme,
        StrKey::UiScale,
        StrKey::ShortcutPreset,
        StrKey::PaneLayout,
        StrKey::InspectorPanel,
        StrKey::LeftAssetRail,
        StrKey::BrowserView,
        StrKey::TrackHeight,
        StrKey::FollowPlayhead,
        StrKey::Toasts,
        // Home launcher
        StrKey::NativeVideoEditor,
        StrKey::StartAProject,
        StrKey::StartProjectHint,
        StrKey::ContinueEditing,
        StrKey::InProgress,
        StrKey::Recent,
        StrKey::NoRecentProjects,
        StrKey::NoRecentHint,
        StrKey::RemoveRecent,
        StrKey::QuickActions,
        StrKey::ImportMediaHint,
        StrKey::SettingsCardHint,
        // Browser / media library
        StrKey::Search,
        StrKey::Transitions,
        StrKey::Captions,
        StrKey::Image,
        StrKey::Missing,
        StrKey::Probing,
        StrKey::Relink,
        StrKey::PlaceOnTimeline,
        StrKey::RemoveFromBin,
        StrKey::ImportFilesHint,
        StrKey::ImportAudioHint,
        StrKey::Title,
        StrKey::TitleHint,
        StrKey::LowerThird,
        StrKey::LowerThirdHint,
        StrKey::Subtitle,
        StrKey::SubtitleHint,
        StrKey::Fade,
        StrKey::BlendsOpacity,
        StrKey::Dissolve,
        StrKey::CrossfadesBothSides,
        StrKey::Wipe,
        StrKey::DirectionalReveal,
        StrKey::PushesIntoFrame,
        StrKey::Vivid,
        StrKey::PunchySaturation,
        StrKey::WarmPreset,
        StrKey::GoldenTemperature,
        StrKey::CoolPreset,
        StrKey::BlueTemperature,
        StrKey::CinematicPreset,
        StrKey::CinematicDesc,
        StrKey::VintagePreset,
        StrKey::VintageDesc,
        StrKey::FadedPreset,
        StrKey::FadedDesc,
        StrKey::NoirPreset,
        StrKey::NoirDesc,
        StrKey::PastelPreset,
        StrKey::PastelDesc,
        StrKey::GoldenHourPreset,
        StrKey::GoldenHourDesc,
        StrKey::ArcticPreset,
        StrKey::ArcticDesc,
        StrKey::DramaPreset,
        StrKey::DramaDesc,
        StrKey::NaturalPreset,
        StrKey::NaturalDesc,
        StrKey::ResetGrade,
        StrKey::BackToNeutral,
        StrKey::NoCaptionsYet,
        StrKey::NoCaptionsHint,
        StrKey::NoMatches,
        StrKey::NothingMatches,
        StrKey::NoMediaYet,
        StrKey::NoAudioYet,
        StrKey::SwitchToList,
        StrKey::SwitchToGrid,
        StrKey::ToggleBrowserView,
        StrKey::HideLibraryRail,
        StrKey::ShowLibraryRail,
        StrKey::ToggleLibraryRail,
        StrKey::ClearSearch,
        // Preview / transport
        StrKey::Fit,
        StrKey::Ready,
        StrKey::Card,
        StrKey::Layers,
        StrKey::Grades,
        StrKey::NothingUnderPlayhead,
        StrKey::RenderingPreview,
        StrKey::RenderingPreviewHint,
        StrKey::NothingAtPlayhead,
        StrKey::NothingAtPlayheadHint,
        StrKey::DecodeFailed,
        StrKey::SafeAreaGuides,
        StrKey::SafeAreaGuide,
        StrKey::ToggleFullscreen,
        StrKey::Fullscreen,
        StrKey::PreviewLabel,
        StrKey::ScopesPanel,
        StrKey::PreviousFrame,
        StrKey::NextFrame,
        StrKey::Loop,
        StrKey::LoopPlayback,
        StrKey::NoCaptionsAtPlayhead,
        StrKey::MissingMedia,
        StrKey::ReimportToRelink,
        // Inspector
        StrKey::Overlay,
        StrKey::Value,
        StrKey::Clip,
        StrKey::Transform,
        StrKey::DeleteClip,
        StrKey::LinkSelectedClips,
        StrKey::Unlink,
        StrKey::Size,
        StrKey::Cycle,
        StrKey::Color,
        StrKey::Box,
        StrKey::Transition,
        StrKey::RemoveTransition,
        StrKey::NoClipSelected,
        StrKey::SelectClipVideoHint,
        StrKey::SelectClipEffectsHint,
        StrKey::SelectClipAudioHint,
        StrKey::Tracks,
        StrKey::Fades,
        StrKey::FadeIn,
        StrKey::FadeOut,
        StrKey::CompoundFadesHint,
        StrKey::Adjust,
        StrKey::Keyframes,
        StrKey::ResetField,
        StrKey::ToggleKeyframe,
        StrKey::DeleteKeyframe,
        StrKey::KeyColor,
        StrKey::InvertMaskToggle,
        StrKey::ThreeDLut,
        StrKey::Loaded,
        StrKey::None,
        StrKey::Canvas,
        StrKey::Name,
        StrKey::Background,
        StrKey::Gradient,
        StrKey::Markers,
        StrKey::NoMarkersYet,
        StrKey::AddMarkerAtPlayhead,
        StrKey::DefaultValue,
        StrKey::ColorIndigo,
        StrKey::ColorIce,
        StrKey::ColorAmber,
        StrKey::ColorBlack,
        // Timeline
        StrKey::Snapping,
        StrKey::FitTimeline,
        StrKey::TimelineIsEmpty,
        StrKey::TimelineEmptyHint,
        StrKey::CannotPlaceOnTrack,
        // Export sheet / dialogs
        StrKey::CloseExport,
        StrKey::Format,
        StrKey::Container,
        StrKey::Resolution,
        StrKey::Quality,
        StrKey::RateControl,
        StrKey::EncoderPreset,
        StrKey::AudioBitrate,
        StrKey::ConstantQualityHint,
        StrKey::Output,
        StrKey::ChangePath,
        StrKey::Exporting,
        StrKey::Completed,
        StrKey::Cancelled,
        StrKey::Failed,
        StrKey::Summary,
        StrKey::FrameRate,
        StrKey::Duration,
        StrKey::ExportingMp4,
        StrKey::Writing,
        StrKey::TimelineDuration,
        StrKey::ExportComplete,
        StrKey::ExportCancelled,
        StrKey::ExportFailed,
        StrKey::CancelExport,
        StrKey::OpenOutputFolder,
        StrKey::OpenProjectPrompt,
        StrKey::RelinkMediaFile,
        StrKey::UnsavedChanges,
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
            StrKey::ExportEncoder => "Export encoder",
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
            StrKey::ScaleX => "Scale X",
            StrKey::ScaleY => "Scale Y",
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
            StrKey::ToolRazorHint => "Razor: click a clip to split it.",
            StrKey::ToolRippleHint => "Ripple: drag an edge to trim and shift downstream.",
            StrKey::ToolRollHint => "Roll: drag a shared edge to move the boundary.",
            StrKey::ToolSlipHint => "Slip: drag a clip body to shift its source window.",
            StrKey::ToolSlideHint => "Slide: drag a clip body; neighbours absorb the gap.",
            StrKey::SafeArea => "Safe area",
            StrKey::LinkClips => "Link clips",
            StrKey::UnlinkClips => "Unlink clips",
            // Shell chrome, menus and shared controls
            StrKey::Home => "Home",
            StrKey::Transport => "Transport",
            StrKey::Stop => "Stop",
            StrKey::PrevEdit => "Previous Edit",
            StrKey::NextEdit => "Next Edit",
            StrKey::GoToStart => "Go to Start",
            StrKey::GoToEnd => "Go to End",
            StrKey::Timeline => "Timeline",
            StrKey::ToggleTimeline => "Toggle Timeline",
            StrKey::ExpandTimeline => "Expand Timeline",
            StrKey::CollapseTimeline => "Collapse Timeline",
            StrKey::ToggleInspector => "Toggle Inspector",
            StrKey::HideInspector => "Hide Inspector",
            StrKey::ShowInspector => "Show Inspector",
            StrKey::Inspector => "Inspector",
            StrKey::Hidden => "Hidden",
            StrKey::Visible => "Visible",
            StrKey::Autosave => "Autosave",
            StrKey::AutosaveOff => "Autosave off",
            StrKey::Cancel => "Cancel",
            StrKey::Close => "Close",
            StrKey::Change => "Change",
            StrKey::Dismiss => "Dismiss",
            StrKey::On => "On",
            StrKey::Off => "Off",
            StrKey::Expanded => "Expanded",
            StrKey::Collapsed => "Collapsed",
            StrKey::Delete => "Delete",
            StrKey::Duplicate => "Duplicate",
            StrKey::Rename => "Rename",
            StrKey::MoveUp => "Move Up",
            StrKey::MoveDown => "Move Down",
            StrKey::LockUnlock => "Lock / Unlock",
            StrKey::MuteUnmute => "Mute / Unmute",
            StrKey::HideShow => "Hide / Show",
            StrKey::ShowTrack => "Show track",
            StrKey::ToggleTrackVisibility => "Toggle track visibility",
            StrKey::ToggleSafeArea => "Toggle Safe Area",
            StrKey::ToggleScopes => "Toggle Scopes",
            StrKey::SettingsSaveFailed => "Settings could not be saved to disk.",
            StrKey::DownloadEngine => "Download Engine",
            StrKey::FfmpegNotFound => "FFmpeg media engine not found — import and export need it.",
            StrKey::ExportEdl => "Export EDL…",
            StrKey::ExportRenderPlan => "Export Render Plan…",
            StrKey::ExportMp4 => "Export MP4…",
            StrKey::CancelMp4Export => "Cancel MP4 Export",
            // Settings modal
            StrKey::General => "General",
            StrKey::Performance => "Performance",
            StrKey::Engine => "Engine",
            StrKey::Interface => "Interface",
            StrKey::CloseSettings => "Close Settings",
            StrKey::DefaultFps => "Default FPS",
            StrKey::DefaultResolution => "Default resolution",
            StrKey::AutosaveInterval => "Autosave interval",
            StrKey::SnapToEdges => "Snap to edits/edges",
            StrKey::FfmpegOverride => "FFmpeg override",
            StrKey::AutoDetect => "(auto-detect)",
            StrKey::TestFfmpeg => "Test FFmpeg",
            StrKey::ClearOverride => "Clear override",
            StrKey::TextFont => "Text font",
            StrKey::NoneFound => "(none found)",
            StrKey::ClearFontOverride => "Clear font override",
            StrKey::FontHint => {
                "Used by drawtext export for text clips; set text_font_path in settings.json to override."
            }
            StrKey::DownloadMediaEngine => "Download Media Engine",
            StrKey::Downloading => "Downloading…",
            StrKey::DownloadHint => {
                "One-time download to %LOCALAPPDATA%\\VICUT\\bin (slim builds)."
            }
            StrKey::FfmpegHint => {
                "Place ffmpeg.exe beside VICUT.exe, set VICUT_FFMPEG, or use tools/ffmpeg/ in dev."
            }
            StrKey::Theme => "Theme",
            StrKey::UiScale => "UI scale",
            StrKey::ShortcutPreset => "Shortcut preset",
            StrKey::PaneLayout => "Pane layout",
            StrKey::InspectorPanel => "Inspector panel",
            StrKey::LeftAssetRail => "Left asset rail",
            StrKey::BrowserView => "Browser view",
            StrKey::TrackHeight => "Track height",
            StrKey::FollowPlayhead => "Follow playhead",
            StrKey::Toasts => "Toasts",
            // Home launcher
            StrKey::NativeVideoEditor => "Native video editor",
            StrKey::StartAProject => "Start a project",
            StrKey::StartProjectHint => "Create a new edit or open an existing .vicut project.",
            StrKey::ContinueEditing => "Continue Editing",
            StrKey::InProgress => "In progress",
            StrKey::Recent => "Recent",
            StrKey::NoRecentProjects => "No recent projects",
            StrKey::NoRecentHint => "Nothing to resume yet - open a project to start editing.",
            StrKey::RemoveRecent => "Remove from recent",
            StrKey::QuickActions => "Quick actions",
            StrKey::ImportMediaHint => "Bring video, audio, or images into the media bin.",
            StrKey::SettingsCardHint => "Theme, language, engine path, and performance.",
            // Browser / media library
            StrKey::Search => "Search",
            StrKey::Transitions => "Transitions",
            StrKey::Captions => "Captions",
            StrKey::Image => "Image",
            StrKey::Missing => "Missing",
            StrKey::Probing => "Probing…",
            StrKey::Relink => "Relink…",
            StrKey::PlaceOnTimeline => "Place on timeline",
            StrKey::RemoveFromBin => "Remove from bin",
            StrKey::ImportFilesHint => {
                "Import files to begin. Clips placed from the bin appear on the timeline."
            }
            StrKey::ImportAudioHint => "Import audio files to place them on the timeline.",
            StrKey::Title => "Title",
            StrKey::TitleHint => "Bold statement text",
            StrKey::LowerThird => "Lower Third",
            StrKey::LowerThirdHint => "Name and role strip",
            StrKey::Subtitle => "Subtitle",
            StrKey::SubtitleHint => "Caption-style line",
            StrKey::Fade => "Fade",
            StrKey::BlendsOpacity => "Blends opacity",
            StrKey::Dissolve => "Dissolve",
            StrKey::CrossfadesBothSides => "Crossfades both sides",
            StrKey::Wipe => "Wipe",
            StrKey::DirectionalReveal => "Directional reveal",
            StrKey::PushesIntoFrame => "Pushes into frame",
            StrKey::Vivid => "Vivid",
            StrKey::PunchySaturation => "Punchy saturation",
            StrKey::WarmPreset => "Warm",
            StrKey::GoldenTemperature => "Golden temperature",
            StrKey::CoolPreset => "Cool",
            StrKey::BlueTemperature => "Blue temperature",
            StrKey::CinematicPreset => "Cinematic",
            StrKey::CinematicDesc => "Muted blockbuster contrast",
            StrKey::VintagePreset => "Vintage",
            StrKey::VintageDesc => "Warm faded film",
            StrKey::FadedPreset => "Faded Film",
            StrKey::FadedDesc => "Lifted blacks, soft contrast",
            StrKey::NoirPreset => "Noir",
            StrKey::NoirDesc => "High-contrast black and white",
            StrKey::PastelPreset => "Soft Pastel",
            StrKey::PastelDesc => "Gentle low-contrast glow",
            StrKey::GoldenHourPreset => "Golden Hour",
            StrKey::GoldenHourDesc => "Warm sunset light",
            StrKey::ArcticPreset => "Arctic",
            StrKey::ArcticDesc => "Cold cyan daylight",
            StrKey::DramaPreset => "Drama",
            StrKey::DramaDesc => "Deep punchy contrast",
            StrKey::NaturalPreset => "Clean Natural",
            StrKey::NaturalDesc => "Subtle true-to-life color",
            StrKey::ResetGrade => "Reset grade",
            StrKey::BackToNeutral => "Back to neutral",
            StrKey::NoCaptionsYet => "No captions yet",
            StrKey::NoCaptionsHint => "Captions added to the project appear here.",
            StrKey::NoMatches => "No matches",
            StrKey::NothingMatches => "Nothing matches",
            StrKey::NoMediaYet => "No media yet",
            StrKey::NoAudioYet => "No audio yet",
            StrKey::SwitchToList => "Switch to list view",
            StrKey::SwitchToGrid => "Switch to grid view",
            StrKey::ToggleBrowserView => "Toggle browser view",
            StrKey::HideLibraryRail => "Hide library rail",
            StrKey::ShowLibraryRail => "Show library rail",
            StrKey::ToggleLibraryRail => "Toggle library rail",
            StrKey::ClearSearch => "Clear search",
            // Preview / transport
            StrKey::Fit => "Fit",
            StrKey::Ready => "Ready",
            StrKey::Card => "card",
            StrKey::Layers => "layers",
            StrKey::Grades => "grades",
            StrKey::NothingUnderPlayhead => {
                "Nothing under the playhead — place media from the Browser, then press Space."
            }
            StrKey::RenderingPreview => "Rendering preview",
            StrKey::RenderingPreviewHint => "Decoding the frame at the playhead.",
            StrKey::NothingAtPlayhead => "Nothing at the playhead",
            StrKey::NothingAtPlayheadHint => "Place media on the timeline, then press Play.",
            StrKey::DecodeFailed => "Decode failed",
            StrKey::SafeAreaGuides => "Safe-area guides",
            StrKey::SafeAreaGuide => "Safe-area guide",
            StrKey::ToggleFullscreen => "Toggle fullscreen",
            StrKey::Fullscreen => "Fullscreen",
            StrKey::PreviewLabel => "Preview",
            StrKey::ScopesPanel => "Scopes panel",
            StrKey::PreviousFrame => "Previous frame",
            StrKey::NextFrame => "Next frame",
            StrKey::Loop => "Loop",
            StrKey::LoopPlayback => "Loop playback",
            StrKey::NoCaptionsAtPlayhead => "No captions at the playhead.",
            StrKey::MissingMedia => "Missing media",
            StrKey::ReimportToRelink => "reimport to relink",
            // Inspector
            StrKey::Overlay => "Overlay",
            StrKey::Value => "Value",
            StrKey::Clip => "Clip",
            StrKey::Transform => "Transform",
            StrKey::DeleteClip => "Delete clip",
            StrKey::LinkSelectedClips => "Link selected clips",
            StrKey::Unlink => "Unlink",
            StrKey::Size => "Size",
            StrKey::Cycle => "Cycle",
            StrKey::Color => "Color",
            StrKey::Box => "Box",
            StrKey::Transition => "Transition",
            StrKey::RemoveTransition => "Remove transition",
            StrKey::NoClipSelected => "No clip selected",
            StrKey::SelectClipVideoHint => "Select a clip in the timeline to edit its properties.",
            StrKey::SelectClipEffectsHint => {
                "Select a clip to adjust color, keyframes, masks and LUTs."
            }
            StrKey::SelectClipAudioHint => "Select a clip to edit volume and fades.",
            StrKey::Tracks => "Tracks",
            StrKey::Fades => "Fades",
            StrKey::FadeIn => "Fade In",
            StrKey::FadeOut => "Fade Out",
            StrKey::CompoundFadesHint => "Compound clip - fades live on its children.",
            StrKey::Adjust => "Adjust",
            StrKey::Keyframes => "Keyframes",
            StrKey::ResetField => "Reset field",
            StrKey::ToggleKeyframe => "Toggle keyframe at playhead",
            StrKey::DeleteKeyframe => "Delete keyframe",
            StrKey::KeyColor => "Key color",
            StrKey::InvertMaskToggle => "Invert mask",
            StrKey::ThreeDLut => "3D LUT",
            StrKey::Loaded => "loaded",
            StrKey::None => "None",
            StrKey::Canvas => "Canvas",
            StrKey::Name => "Name",
            StrKey::Background => "Background",
            StrKey::Gradient => "Gradient",
            StrKey::Markers => "Markers",
            StrKey::NoMarkersYet => "No markers yet.",
            StrKey::AddMarkerAtPlayhead => "Add marker at playhead",
            StrKey::DefaultValue => "default",
            StrKey::ColorIndigo => "Indigo",
            StrKey::ColorIce => "Ice",
            StrKey::ColorAmber => "Amber",
            StrKey::ColorBlack => "Black",
            // Timeline
            StrKey::Snapping => "Snapping",
            StrKey::FitTimeline => "Fit timeline to view",
            StrKey::TimelineIsEmpty => "Timeline is empty",
            StrKey::TimelineEmptyHint => {
                "Import media from the Browser, or drop files here, then place them on a track."
            }
            StrKey::CannotPlaceOnTrack => "cannot be placed on that track",
            // Export sheet / dialogs
            StrKey::CloseExport => "Close export",
            StrKey::Format => "Format",
            StrKey::Container => "Container",
            StrKey::Resolution => "Resolution",
            StrKey::Quality => "Quality",
            StrKey::RateControl => "Rate control",
            StrKey::EncoderPreset => "Encoder preset",
            StrKey::AudioBitrate => "Audio bitrate",
            StrKey::ConstantQualityHint => {
                "Constant-quality encoding: file size depends on content."
            }
            StrKey::Output => "Output",
            StrKey::ChangePath => "Change Path…",
            StrKey::Exporting => "Exporting",
            StrKey::Completed => "Completed",
            StrKey::Cancelled => "Cancelled",
            StrKey::Failed => "Failed",
            StrKey::Summary => "Summary",
            StrKey::FrameRate => "Frame rate",
            StrKey::Duration => "Duration",
            StrKey::ExportingMp4 => "Exporting MP4",
            StrKey::Writing => "Writing",
            StrKey::TimelineDuration => "Timeline duration",
            StrKey::ExportComplete => "Export complete",
            StrKey::ExportCancelled => "Export cancelled.",
            StrKey::ExportFailed => "Export failed",
            StrKey::CancelExport => "Cancel Export",
            StrKey::OpenOutputFolder => "Open Output Folder",
            StrKey::OpenProjectPrompt => "Open VICUT project",
            StrKey::RelinkMediaFile => "Relink media file",
            StrKey::UnsavedChanges => {
                "Unsaved changes — save before opening another project or closing VICUT."
            }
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
            StrKey::ExportEncoder => "مشفر التصدير",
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
            StrKey::ScaleX => "مقياس س",
            StrKey::ScaleY => "مقياس ص",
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
            StrKey::ToolRazorHint => "شفرة: انقر على مقطع لتقسيمه.",
            StrKey::ToolRippleHint => "تموج: اسحب حافة للقص وإزاحة المقاطع التالية.",
            StrKey::ToolRollHint => "تدحرج: اسحب حافة مشتركة لنقل الحد الفاصل.",
            StrKey::ToolSlipHint => "انزلاق: اسحب جسم المقطع لإزاحة نافذة المصدر.",
            StrKey::ToolSlideHint => "إزاحة: اسحب جسم المقطع؛ يمتص المجاورون الفجوة.",
            StrKey::SafeArea => "منطقة آمنة",
            StrKey::LinkClips => "ربط المقاطع",
            StrKey::UnlinkClips => "فك ربط المقاطع",
            // Shell chrome, menus and shared controls
            StrKey::Home => "الرئيسية",
            StrKey::Transport => "النقل",
            StrKey::Stop => "إيقاف",
            StrKey::PrevEdit => "التحرير السابق",
            StrKey::NextEdit => "التحرير التالي",
            StrKey::GoToStart => "إلى البداية",
            StrKey::GoToEnd => "إلى النهاية",
            StrKey::Timeline => "الخط الزمني",
            StrKey::ToggleTimeline => "إظهار/إخفاء الخط الزمني",
            StrKey::ExpandTimeline => "توسيع الخط الزمني",
            StrKey::CollapseTimeline => "طي الخط الزمني",
            StrKey::ToggleInspector => "إظهار/إخفاء المفتش",
            StrKey::HideInspector => "إخفاء المفتش",
            StrKey::ShowInspector => "إظهار المفتش",
            StrKey::Inspector => "المفتش",
            StrKey::Hidden => "مخفي",
            StrKey::Visible => "ظاهر",
            StrKey::Autosave => "حفظ تلقائي",
            StrKey::AutosaveOff => "الحفظ التلقائي معطّل",
            StrKey::Cancel => "إلغاء",
            StrKey::Close => "إغلاق",
            StrKey::Change => "تغيير",
            StrKey::Dismiss => "تجاهل",
            StrKey::On => "مفعّل",
            StrKey::Off => "معطّل",
            StrKey::Expanded => "موسّع",
            StrKey::Collapsed => "مطوي",
            StrKey::Delete => "حذف",
            StrKey::Duplicate => "تكرار",
            StrKey::Rename => "إعادة تسمية",
            StrKey::MoveUp => "نقل لأعلى",
            StrKey::MoveDown => "نقل لأسفل",
            StrKey::LockUnlock => "قفل / إلغاء القفل",
            StrKey::MuteUnmute => "كتم / إلغاء الكتم",
            StrKey::HideShow => "إخفاء / إظهار",
            StrKey::ShowTrack => "إظهار المسار",
            StrKey::ToggleTrackVisibility => "تبديل ظهور المسار",
            StrKey::ToggleSafeArea => "تبديل المنطقة الآمنة",
            StrKey::ToggleScopes => "تبديل النطاقات",
            StrKey::SettingsSaveFailed => "تعذّر حفظ الإعدادات على القرص.",
            StrKey::DownloadEngine => "تنزيل المحرك",
            StrKey::FfmpegNotFound => "لم يُعثر على محرك وسائط FFmpeg — الاستيراد والتصدير يحتاجانه.",
            StrKey::ExportEdl => "تصدير EDL…",
            StrKey::ExportRenderPlan => "تصدير خطة العرض…",
            StrKey::ExportMp4 => "تصدير MP4…",
            StrKey::CancelMp4Export => "إلغاء تصدير MP4",
            // Settings modal
            StrKey::General => "عام",
            StrKey::Performance => "الأداء",
            StrKey::Engine => "المحرك",
            StrKey::Interface => "الواجهة",
            StrKey::CloseSettings => "إغلاق الإعدادات",
            StrKey::DefaultFps => "معدل الإطارات الافتراضي",
            StrKey::DefaultResolution => "الدقة الافتراضية",
            StrKey::AutosaveInterval => "فاصل الحفظ التلقائي",
            StrKey::SnapToEdges => "الالتقاط عند نقاط التحرير والحواف",
            StrKey::FfmpegOverride => "تجاوز FFmpeg",
            StrKey::AutoDetect => "(كشف تلقائي)",
            StrKey::TestFfmpeg => "اختبار FFmpeg",
            StrKey::ClearOverride => "مسح التجاوز",
            StrKey::TextFont => "خط النص",
            StrKey::NoneFound => "(لم يُعثر على شيء)",
            StrKey::ClearFontOverride => "مسح تجاوز الخط",
            StrKey::FontHint => {
                "يُستخدم في تصدير drawtext لمقاطع النص؛ عيّن text_font_path في settings.json للتجاوز."
            }
            StrKey::DownloadMediaEngine => "تنزيل محرك الوسائط",
            StrKey::Downloading => "جارٍ التنزيل…",
            StrKey::DownloadHint => {
                "تنزيل لمرة واحدة إلى %LOCALAPPDATA%\\VICUT\\bin (النسخ الخفيفة)."
            }
            StrKey::FfmpegHint => {
                "ضع ffmpeg.exe بجانب VICUT.exe، أو عيّن VICUT_FFMPEG، أو استخدم tools/ffmpeg/ أثناء التطوير."
            }
            StrKey::Theme => "المظهر",
            StrKey::UiScale => "مقياس الواجهة",
            StrKey::ShortcutPreset => "إعداد الاختصارات",
            StrKey::PaneLayout => "تخطيط الأجزاء",
            StrKey::InspectorPanel => "لوحة المفتش",
            StrKey::LeftAssetRail => "شريط الأصول الأيسر",
            StrKey::BrowserView => "عرض المتصفح",
            StrKey::TrackHeight => "ارتفاع المسار",
            StrKey::FollowPlayhead => "متابعة المؤشر",
            StrKey::Toasts => "الإشعارات المنبثقة",
            // Home launcher
            StrKey::NativeVideoEditor => "محرر فيديو أصلي",
            StrKey::StartAProject => "ابدأ مشروعًا",
            StrKey::StartProjectHint => "أنشئ تحريرًا جديدًا أو افتح مشروع .vicut موجودًا.",
            StrKey::ContinueEditing => "متابعة التحرير",
            StrKey::InProgress => "قيد التقدم",
            StrKey::Recent => "الأخيرة",
            StrKey::NoRecentProjects => "لا توجد مشاريع حديثة",
            StrKey::NoRecentHint => "لا يوجد ما يمكن متابعته بعد - افتح مشروعًا لبدء التحرير.",
            StrKey::RemoveRecent => "إزالة من الأخيرة",
            StrKey::QuickActions => "إجراءات سريعة",
            StrKey::ImportMediaHint => "أدخل الفيديو أو الصوت أو الصور إلى سلة الوسائط.",
            StrKey::SettingsCardHint => "المظهر واللغة ومسار المحرك والأداء.",
            // Browser / media library
            StrKey::Search => "بحث",
            StrKey::Transitions => "الانتقالات",
            StrKey::Captions => "التعليقات",
            StrKey::Image => "صورة",
            StrKey::Missing => "مفقود",
            StrKey::Probing => "جارٍ الفحص…",
            StrKey::Relink => "إعادة ربط…",
            StrKey::PlaceOnTimeline => "وضع في الخط الزمني",
            StrKey::RemoveFromBin => "إزالة من السلة",
            StrKey::ImportFilesHint => {
                "استورد ملفات للبدء. تظهر المقاطع الموضوعة من السلة في الخط الزمني."
            }
            StrKey::ImportAudioHint => "استورد ملفات صوتية لوضعها في الخط الزمني.",
            StrKey::Title => "عنوان",
            StrKey::TitleHint => "نص بارز",
            StrKey::LowerThird => "الشريط السفلي",
            StrKey::LowerThirdHint => "شريط الاسم والدور",
            StrKey::Subtitle => "ترجمة",
            StrKey::SubtitleHint => "سطر بنمط التعليق",
            StrKey::Fade => "تلاشٍ",
            StrKey::BlendsOpacity => "يمزج العتامة",
            StrKey::Dissolve => "ذوبان",
            StrKey::CrossfadesBothSides => "يمزج الجانبين",
            StrKey::Wipe => "مسح",
            StrKey::DirectionalReveal => "كشف اتجاهي",
            StrKey::PushesIntoFrame => "يدفع إلى الإطار",
            StrKey::Vivid => "زاهي",
            StrKey::PunchySaturation => "تشبع قوي",
            StrKey::WarmPreset => "دافئ",
            StrKey::GoldenTemperature => "حرارة ذهبية",
            StrKey::CoolPreset => "بارد",
            StrKey::BlueTemperature => "حرارة زرقاء",
            StrKey::CinematicPreset => "سينمائي",
            StrKey::CinematicDesc => "تباين هادئ بأسلوب أفلام",
            StrKey::VintagePreset => "عتيق",
            StrKey::VintageDesc => "فيلم دافئ باهت",
            StrKey::FadedPreset => "فيلم باهت",
            StrKey::FadedDesc => "ظلال مرفوعة وتباين ناعم",
            StrKey::NoirPreset => "نوار",
            StrKey::NoirDesc => "أبيض وأسود عالي التباين",
            StrKey::PastelPreset => "باستيل ناعم",
            StrKey::PastelDesc => "توهج خفيف منخفض التباين",
            StrKey::GoldenHourPreset => "الساعة الذهبية",
            StrKey::GoldenHourDesc => "ضوء غروب دافئ",
            StrKey::ArcticPreset => "قطبي",
            StrKey::ArcticDesc => "نهار سماوي بارد",
            StrKey::DramaPreset => "درامي",
            StrKey::DramaDesc => "تباين عميق وقوي",
            StrKey::NaturalPreset => "طبيعي نقي",
            StrKey::NaturalDesc => "لون واقعي خفيف",
            StrKey::ResetGrade => "إعادة تعيين التدرج",
            StrKey::BackToNeutral => "العودة إلى المحايد",
            StrKey::NoCaptionsYet => "لا توجد تعليقات بعد",
            StrKey::NoCaptionsHint => "تظهر هنا التعليقات المضافة إلى المشروع.",
            StrKey::NoMatches => "لا توجد نتائج",
            StrKey::NothingMatches => "لا شيء يطابق",
            StrKey::NoMediaYet => "لا توجد وسائط بعد",
            StrKey::NoAudioYet => "لا يوجد صوت بعد",
            StrKey::SwitchToList => "التبديل إلى عرض القائمة",
            StrKey::SwitchToGrid => "التبديل إلى عرض الشبكة",
            StrKey::ToggleBrowserView => "تبديل عرض المتصفح",
            StrKey::HideLibraryRail => "إخفاء شريط المكتبة",
            StrKey::ShowLibraryRail => "إظهار شريط المكتبة",
            StrKey::ToggleLibraryRail => "تبديل شريط المكتبة",
            StrKey::ClearSearch => "مسح البحث",
            // Preview / transport
            StrKey::Fit => "ملاءمة",
            StrKey::Ready => "جاهز",
            StrKey::Card => "بطاقة",
            StrKey::Layers => "طبقات",
            StrKey::Grades => "تدرجات",
            StrKey::NothingUnderPlayhead => "لا شيء تحت المؤشر — ضع وسائط من المتصفح ثم اضغط مسافة.",
            StrKey::RenderingPreview => "جارٍ عرض المعاينة",
            StrKey::RenderingPreviewHint => "يُفكّ ترميز الإطار عند المؤشر.",
            StrKey::NothingAtPlayhead => "لا شيء عند المؤشر",
            StrKey::NothingAtPlayheadHint => "ضع وسائط في الخط الزمني ثم اضغط تشغيل.",
            StrKey::DecodeFailed => "فشل فك الترميز",
            StrKey::SafeAreaGuides => "أدلة المنطقة الآمنة",
            StrKey::SafeAreaGuide => "دليل المنطقة الآمنة",
            StrKey::ToggleFullscreen => "تبديل ملء الشاشة",
            StrKey::Fullscreen => "ملء الشاشة",
            StrKey::PreviewLabel => "المعاينة",
            StrKey::ScopesPanel => "لوحة النطاقات",
            StrKey::PreviousFrame => "الإطار السابق",
            StrKey::NextFrame => "الإطار التالي",
            StrKey::Loop => "تكرار",
            StrKey::LoopPlayback => "تكرار التشغيل",
            StrKey::NoCaptionsAtPlayhead => "لا توجد تعليقات عند المؤشر.",
            StrKey::MissingMedia => "وسائط مفقودة",
            StrKey::ReimportToRelink => "أعد الاستيراد لإعادة الربط",
            // Inspector
            StrKey::Overlay => "تراكب",
            StrKey::Value => "القيمة",
            StrKey::Clip => "مقطع",
            StrKey::Transform => "تحويل",
            StrKey::DeleteClip => "حذف المقطع",
            StrKey::LinkSelectedClips => "ربط المقاطع المحددة",
            StrKey::Unlink => "فك الربط",
            StrKey::Size => "الحجم",
            StrKey::Cycle => "تبديل",
            StrKey::Color => "اللون",
            StrKey::Box => "الصندوق",
            StrKey::Transition => "انتقال",
            StrKey::RemoveTransition => "إزالة الانتقال",
            StrKey::NoClipSelected => "لم يُحدد مقطع",
            StrKey::SelectClipVideoHint => "حدد مقطعًا في الخط الزمني لتحرير خصائصه.",
            StrKey::SelectClipEffectsHint => {
                "حدد مقطعًا لضبط اللون والإطارات المفتاحية والأقنعة و LUT."
            }
            StrKey::SelectClipAudioHint => "حدد مقطعًا لتحرير مستوى الصوت والتلاشي.",
            StrKey::Tracks => "المسارات",
            StrKey::Fades => "التلاشي",
            StrKey::FadeIn => "تلاشي الدخول",
            StrKey::FadeOut => "تلاشي الخروج",
            StrKey::CompoundFadesHint => "مقطع مركب - التلاشي على مقاطعه الفرعية.",
            StrKey::Adjust => "ضبط",
            StrKey::Keyframes => "الإطارات المفتاحية",
            StrKey::ResetField => "إعادة تعيين الحقل",
            StrKey::ToggleKeyframe => "تبديل الإطار المفتاحي عند المؤشر",
            StrKey::DeleteKeyframe => "حذف الإطار المفتاحي",
            StrKey::KeyColor => "لون المفتاح",
            StrKey::InvertMaskToggle => "عكس القناع",
            StrKey::ThreeDLut => "LUT ثلاثي الأبعاد",
            StrKey::Loaded => "محمل",
            StrKey::None => "لا شيء",
            StrKey::Canvas => "اللوحة",
            StrKey::Name => "الاسم",
            StrKey::Background => "الخلفية",
            StrKey::Gradient => "تدرج",
            StrKey::Markers => "العلامات",
            StrKey::NoMarkersYet => "لا توجد علامات بعد.",
            StrKey::AddMarkerAtPlayhead => "إضافة علامة عند المؤشر",
            StrKey::DefaultValue => "افتراضي",
            StrKey::ColorIndigo => "نيلي",
            StrKey::ColorIce => "ثلجي",
            StrKey::ColorAmber => "كهرماني",
            StrKey::ColorBlack => "أسود",
            // Timeline
            StrKey::Snapping => "الالتقاط",
            StrKey::FitTimeline => "ملاءمة الخط الزمني للعرض",
            StrKey::TimelineIsEmpty => "الخط الزمني فارغ",
            StrKey::TimelineEmptyHint => {
                "استورد وسائط من المتصفح أو أفلت الملفات هنا ثم ضعها على مسار."
            }
            StrKey::CannotPlaceOnTrack => "لا يمكن وضعه على ذلك المسار",
            // Export sheet / dialogs
            StrKey::CloseExport => "إغلاق التصدير",
            StrKey::Format => "الصيغة",
            StrKey::Container => "الحاوية",
            StrKey::Resolution => "الدقة",
            StrKey::Quality => "الجودة",
            StrKey::RateControl => "التحكم بالمعدل",
            StrKey::EncoderPreset => "إعداد الترميز",
            StrKey::AudioBitrate => "معدل بت الصوت",
            StrKey::ConstantQualityHint => "ترميز بجودة ثابتة: يعتمد حجم الملف على المحتوى.",
            StrKey::Output => "الإخراج",
            StrKey::ChangePath => "تغيير المسار…",
            StrKey::Exporting => "جارٍ التصدير",
            StrKey::Completed => "اكتمل",
            StrKey::Cancelled => "أُلغي",
            StrKey::Failed => "فشل",
            StrKey::Summary => "الملخص",
            StrKey::FrameRate => "معدل الإطارات",
            StrKey::Duration => "المدة",
            StrKey::ExportingMp4 => "جارٍ تصدير MP4",
            StrKey::Writing => "جارٍ الكتابة",
            StrKey::TimelineDuration => "مدة الخط الزمني",
            StrKey::ExportComplete => "اكتمل التصدير",
            StrKey::ExportCancelled => "أُلغي التصدير.",
            StrKey::ExportFailed => "فشل التصدير",
            StrKey::CancelExport => "إلغاء التصدير",
            StrKey::OpenOutputFolder => "فتح مجلد الإخراج",
            StrKey::OpenProjectPrompt => "فتح مشروع VICUT",
            StrKey::RelinkMediaFile => "إعادة ربط ملف وسائط",
            StrKey::UnsavedChanges => "تغييرات غير محفوظة — احفظ قبل فتح مشروع آخر أو إغلاق VICUT.",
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
