use std::sync::OnceLock;

#[cfg(test)]
use std::f32::consts::PI;

use gpui::{Hsla, Rems, Window, WindowAppearance, rems};

#[cfg(test)]
use gpui::Rgba;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SemanticColors {
    pub background: Hsla,
    pub foreground: Hsla,
    pub card: Hsla,
    pub card_foreground: Hsla,
    pub popover: Hsla,
    pub popover_foreground: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub secondary: Hsla,
    pub secondary_foreground: Hsla,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub accent: Hsla,
    pub accent_foreground: Hsla,
    pub destructive: Hsla,
    pub border: Hsla,
    pub input: Hsla,
    pub ring: Hsla,
    pub chart_1: Hsla,
    pub chart_2: Hsla,
    pub chart_3: Hsla,
    pub chart_4: Hsla,
    pub chart_5: Hsla,
    pub sidebar: Hsla,
    pub sidebar_foreground: Hsla,
    pub sidebar_primary: Hsla,
    pub sidebar_primary_foreground: Hsla,
    pub sidebar_accent: Hsla,
    pub sidebar_accent_foreground: Hsla,
    pub sidebar_border: Hsla,
    pub sidebar_ring: Hsla,
    // Editor surfaces, interaction states and media-type tokens
    // (CapCut-parity design system, Phase 0).
    pub accent_hover: Hsla,
    pub accent_pressed: Hsla,
    pub accent_tint: Hsla,
    pub selection: Hsla,
    pub focus_ring: Hsla,
    pub window: Hsla,
    pub panel: Hsla,
    pub panel_elevated: Hsla,
    pub overlay_scrim: Hsla,
    pub monitor: Hsla,
    pub timeline: Hsla,
    pub track_header: Hsla,
    pub ruler: Hsla,
    pub lane_alt: Hsla,
    pub playhead: Hsla,
    pub snap_indicator: Hsla,
    pub clip_video: Hsla,
    pub clip_audio: Hsla,
    pub clip_text: Hsla,
    pub clip_effect: Hsla,
    pub clip_transition: Hsla,
    pub clip_caption: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub info: Hsla,
}

/// Corner-radius scale in rems (compact, sharp-crisp geometry).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub xs: Rems,
    pub sm: Rems,
    pub md: Rems,
    pub lg: Rems,
    pub xl: Rems,
}

impl Default for Radii {
    fn default() -> Self {
        Self {
            xs: rems(0.25),
            sm: rems(0.375),
            md: rems(0.5),
            lg: rems(0.625),
            xl: rems(0.75),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub colors: SemanticColors,
    pub radii: Radii,
    /// Legacy single radius, kept in sync with `radii.md`.
    pub radius: Rems,
}

static LIGHT_THEME: OnceLock<Theme> = OnceLock::new();
static DARK_THEME: OnceLock<Theme> = OnceLock::new();

/// User-selected theme mode (Settings → Appearance). Defaults to
/// `IndigoDark` per the design system; `Auto` follows the OS appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    Auto,
    #[default]
    IndigoDark,
    IceLight,
}

static THEME_MODE: OnceLock<std::sync::Mutex<ThemeMode>> = OnceLock::new();

pub fn theme_mode() -> ThemeMode {
    *THEME_MODE
        .get_or_init(|| std::sync::Mutex::new(ThemeMode::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn set_theme_mode(mode: ThemeMode) {
    *THEME_MODE
        .get_or_init(|| std::sync::Mutex::new(ThemeMode::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = mode;
}

fn hex(code: u32) -> Hsla {
    Hsla::from(gpui::rgb(code))
}

/// Hex RGB plus an explicit alpha channel (0.0..=1.0).
fn rgba_hex(code: u32, alpha: f32) -> Hsla {
    let mut color = gpui::rgb(code);
    color.a = alpha;
    Hsla::from(color)
}

impl Theme {
    pub fn for_appearance(appearance: WindowAppearance) -> &'static Self {
        match theme_mode() {
            ThemeMode::IndigoDark => DARK_THEME.get_or_init(Self::dark),
            ThemeMode::IceLight => LIGHT_THEME.get_or_init(Self::light),
            ThemeMode::Auto => match appearance {
                WindowAppearance::Light | WindowAppearance::VibrantLight => {
                    LIGHT_THEME.get_or_init(Self::light)
                }
                WindowAppearance::Dark | WindowAppearance::VibrantDark => {
                    DARK_THEME.get_or_init(Self::dark)
                }
            },
        }
    }

    fn light() -> Self {
        // Brand Identity Light: pure #FFFFFF contrast, #09090B Obsidian text,
        // #4F46E5 Indigo primary, #F59E0B Gold pro accent, #EF4444 Red REC/cut.
        let radii = Radii::default();
        Self {
            colors: SemanticColors {
                background: hex(0xFFFFFF),
                foreground: hex(0x09090B),
                card: hex(0xFFFFFF),
                card_foreground: hex(0x09090B),
                popover: hex(0xFFFFFF),
                popover_foreground: hex(0x09090B),
                primary: hex(0x4F46E5),
                primary_foreground: hex(0xFFFFFF),
                secondary: hex(0xF4F4F5),
                secondary_foreground: hex(0x09090B),
                muted: hex(0xFAFAFA),
                muted_foreground: hex(0x71717A),
                accent: hex(0x4F46E5),
                accent_foreground: hex(0xFFFFFF),
                destructive: hex(0xEF4444),
                border: hex(0xE4E4E7),
                input: hex(0xE4E4E7),
                ring: hex(0x4F46E5),
                chart_1: hex(0x4F46E5),
                chart_2: hex(0x10B981),
                chart_3: hex(0xF59E0B),
                chart_4: hex(0x06B6D4),
                chart_5: hex(0xEF4444),
                sidebar: hex(0xFAFAFA),
                sidebar_foreground: hex(0x09090B),
                sidebar_primary: hex(0x4F46E5),
                sidebar_primary_foreground: hex(0xFFFFFF),
                sidebar_accent: hex(0xEEF2FF),
                sidebar_accent_foreground: hex(0x09090B),
                sidebar_border: hex(0xE4E4E7),
                sidebar_ring: hex(0x4F46E5),
                accent_hover: hex(0x6366F1),
                accent_pressed: hex(0x4338CA),
                accent_tint: rgba_hex(0x4F46E5, 0.12),
                selection: hex(0x4F46E5),
                focus_ring: hex(0x6366F1),
                window: hex(0xFFFFFF),
                panel: hex(0xFAFAFA),
                panel_elevated: hex(0xFFFFFF),
                overlay_scrim: rgba_hex(0x09090B, 0.35),
                monitor: hex(0x09090B),
                timeline: hex(0xF4F4F5),
                track_header: hex(0xFAFAFA),
                ruler: hex(0xF4F4F5),
                lane_alt: hex(0xFAFAFA),
                playhead: hex(0xEF4444),
                snap_indicator: hex(0xF59E0B),
                clip_video: hex(0x4F46E5),
                clip_audio: hex(0x059669),
                clip_text: hex(0xF59E0B),
                clip_effect: hex(0x0891B2),
                clip_transition: hex(0x7C3AED),
                clip_caption: hex(0xEA580C),
                success: hex(0x16A34A),
                warning: hex(0xF59E0B),
                info: hex(0x0891B2),
            },
            radii,
            radius: radii.md,
        }
    }

    fn dark() -> Self {
        // Brand Identity Dark (default): Obsidian #09090B base, #111114 panels,
        // #FFFFFF contrast, #4F46E5 Indigo primary, #F59E0B Gold pro, #EF4444 Red REC.
        let radii = Radii::default();
        Self {
            colors: SemanticColors {
                background: hex(0x09090B),
                foreground: hex(0xFFFFFF),
                card: hex(0x111114),
                card_foreground: hex(0xFFFFFF),
                popover: hex(0x18181B),
                popover_foreground: hex(0xFFFFFF),
                primary: hex(0x4F46E5),
                primary_foreground: hex(0xFFFFFF),
                secondary: hex(0x18181B),
                secondary_foreground: hex(0xFFFFFF),
                muted: hex(0x111114),
                muted_foreground: hex(0xA1A1AA),
                accent: hex(0x4F46E5),
                accent_foreground: hex(0xFFFFFF),
                destructive: hex(0xEF4444),
                border: hex(0x27272A),
                input: hex(0x27272A),
                ring: hex(0x4F46E5),
                chart_1: hex(0x4F46E5),
                chart_2: hex(0x10B981),
                chart_3: hex(0xF59E0B),
                chart_4: hex(0x06B6D4),
                chart_5: hex(0xEF4444),
                sidebar: hex(0x111114),
                sidebar_foreground: hex(0xFFFFFF),
                sidebar_primary: hex(0x4F46E5),
                sidebar_primary_foreground: hex(0xFFFFFF),
                sidebar_accent: hex(0x18181B),
                sidebar_accent_foreground: hex(0xFFFFFF),
                sidebar_border: hex(0x27272A),
                sidebar_ring: hex(0x4F46E5),
                accent_hover: hex(0x6366F1),
                accent_pressed: hex(0x4338CA),
                accent_tint: rgba_hex(0x4F46E5, 0.16),
                selection: hex(0x4F46E5),
                focus_ring: hex(0x6366F1),
                window: hex(0x09090B),
                panel: hex(0x111114),
                panel_elevated: hex(0x111114),
                overlay_scrim: rgba_hex(0x09090B, 0.65),
                monitor: hex(0x000000),
                timeline: hex(0x09090B),
                track_header: hex(0x111114),
                ruler: hex(0x09090B),
                lane_alt: hex(0x0D0D10),
                playhead: hex(0xEF4444),
                snap_indicator: hex(0xF59E0B),
                clip_video: hex(0x4F46E5),
                clip_audio: hex(0x10B981),
                clip_text: hex(0xF59E0B),
                clip_effect: hex(0x06B6D4),
                clip_transition: hex(0x8B5CF6),
                clip_caption: hex(0xF97316),
                success: hex(0x22C55E),
                warning: hex(0xF59E0B),
                info: hex(0x06B6D4),
            },
            radii,
            radius: radii.md,
        }
    }
}

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for Window {
    fn theme(&self) -> &Theme {
        Theme::for_appearance(self.appearance())
    }
}

#[cfg(test)]
fn oklch(lightness: f32, chroma: f32, hue_degrees: f32) -> Hsla {
    oklch_with_alpha(lightness, chroma, hue_degrees, 1.0)
}

#[cfg(test)]
fn oklch_with_alpha(lightness: f32, chroma: f32, hue_degrees: f32, alpha: f32) -> Hsla {
    let hue_radians = hue_degrees * PI / 180.0;
    let a = chroma * hue_radians.cos();
    let b = chroma * hue_radians.sin();

    let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);

    let red = linear_srgb_to_srgb(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s);
    let green = linear_srgb_to_srgb(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s);
    let blue = linear_srgb_to_srgb(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s);

    Hsla::from(Rgba {
        r: red.clamp(0.0, 1.0),
        g: green.clamp(0.0, 1.0),
        b: blue.clamp(0.0, 1.0),
        a: alpha.clamp(0.0, 1.0),
    })
}

#[cfg(test)]
fn linear_srgb_to_srgb(channel: f32) -> f32 {
    if channel >= 0.003_130_8 {
        1.055 * channel.powf(1.0 / 2.4) - 0.055
    } else {
        12.92 * channel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_neutral_oklch_endpoints() {
        let black = Rgba::from(oklch(0.0, 0.0, 0.0));
        let white = Rgba::from(oklch(1.0, 0.0, 0.0));

        assert_eq!(
            black,
            Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            }
        );
        assert!((white.r - 1.0).abs() < f32::EPSILON);
        assert!((white.g - 1.0).abs() < f32::EPSILON);
        assert!((white.b - 1.0).abs() < f32::EPSILON);
        assert!((white.a - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn dark_theme_uses_graphite_ladder_with_indigo_accent() {
        let dark = Theme::dark();
        assert_eq!(dark.colors.background, hex(0x09090B));
        assert_eq!(dark.colors.border, hex(0x27272A));
        assert_eq!(dark.colors.primary, hex(0x4F46E5));
        assert_eq!(dark.colors.window, hex(0x09090B));
        assert_eq!(dark.colors.panel, hex(0x111114));
        assert_eq!(dark.colors.panel_elevated, hex(0x111114));
        assert_eq!(dark.colors.timeline, hex(0x09090B));
        assert_eq!(dark.colors.playhead, hex(0xEF4444));
        assert_eq!(dark.colors.warning, hex(0xF59E0B));
        assert_eq!(dark.colors.clip_audio, hex(0x10B981));
        assert_ne!(dark.colors.background, oklch(0.0, 0.0, 0.0));
    }

    #[test]
    fn radii_ladder_matches_legacy_radius() {
        let dark = Theme::dark();
        assert_eq!(dark.radii, Radii::default());
        assert_eq!(dark.radius, dark.radii.md);
        assert_eq!(dark.radii.xs, rems(0.25));
        assert_eq!(dark.radii.xl, rems(0.75));
        let light = Theme::light();
        assert_eq!(light.radius, light.radii.md);
    }

    #[test]
    fn translucent_tokens_keep_their_alpha() {
        let dark = Theme::dark();
        assert!((dark.colors.accent_tint.a - 0.16).abs() < 1e-6);
        assert!((dark.colors.overlay_scrim.a - 0.65).abs() < 1e-6);
    }

    #[test]
    fn light_theme_uses_ice_white_palette() {
        let light = Theme::light();
        assert_eq!(light.colors.background, hex(0xFFFFFF));
        assert_eq!(light.colors.card, hex(0xFFFFFF));
        assert_eq!(light.colors.border, hex(0xE4E4E7));
    }

    #[test]
    fn selects_theme_for_system_appearance() {
        // The mode override defaults to IndigoDark; Auto follows the OS.
        set_theme_mode(ThemeMode::Auto);
        let light = Theme::for_appearance(WindowAppearance::Light);
        let dark = Theme::for_appearance(WindowAppearance::Dark);

        assert!(std::ptr::eq(
            light,
            Theme::for_appearance(WindowAppearance::VibrantLight)
        ));
        assert!(std::ptr::eq(
            dark,
            Theme::for_appearance(WindowAppearance::VibrantDark)
        ));
        assert_ne!(light.colors.background, dark.colors.background);
    }
}
