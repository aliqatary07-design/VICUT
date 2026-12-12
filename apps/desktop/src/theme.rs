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
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub colors: SemanticColors,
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
        // Ice White Light: bright ice surfaces, indigo accent, slate text.
        Self {
            colors: SemanticColors {
                background: hex(0xEEF2F9),
                foreground: hex(0x111827),
                card: hex(0xFFFFFF),
                card_foreground: hex(0x111827),
                popover: hex(0xFFFFFF),
                popover_foreground: hex(0x111827),
                primary: hex(0x4F46E5),
                primary_foreground: hex(0xFFFFFF),
                secondary: hex(0xE2E8F5),
                secondary_foreground: hex(0x111827),
                muted: hex(0xF8FAFC),
                muted_foreground: hex(0x64748B),
                accent: hex(0xEEF2FF),
                accent_foreground: hex(0x111827),
                destructive: hex(0xE11D48),
                border: hex(0xD8E0F0),
                input: hex(0xD8E0F0),
                ring: hex(0x4F46E5),
                chart_1: hex(0x6366F1),
                chart_2: hex(0x10B981),
                chart_3: hex(0xF59E0B),
                chart_4: hex(0x06B6D4),
                chart_5: hex(0x22C55E),
                sidebar: hex(0xF8FAFC),
                sidebar_foreground: hex(0x111827),
                sidebar_primary: hex(0x4F46E5),
                sidebar_primary_foreground: hex(0xFFFFFF),
                sidebar_accent: hex(0xEEF2FF),
                sidebar_accent_foreground: hex(0x111827),
                sidebar_border: hex(0xD8E0F0),
                sidebar_ring: hex(0x4F46E5),
            },
            radius: rems(0.5),
        }
    }

    fn dark() -> Self {
        // Indigo Studio Dark (default): deep indigo-tinted slate surfaces —
        // never dead black — ice-white text, indigo accent.
        Self {
            colors: SemanticColors {
                background: hex(0x0B0E18),
                foreground: hex(0xF4F7FB),
                card: hex(0x1A2136),
                card_foreground: hex(0xF4F7FB),
                popover: hex(0x1A2136),
                popover_foreground: hex(0xF4F7FB),
                primary: hex(0x4F46E5),
                primary_foreground: hex(0xFFFFFF),
                secondary: hex(0x1D243B),
                secondary_foreground: hex(0xF4F7FB),
                muted: hex(0x121726),
                muted_foreground: hex(0x8E9BBF),
                accent: hex(0x1A2136),
                accent_foreground: hex(0xF4F7FB),
                destructive: hex(0xF43F5E),
                border: hex(0x263152),
                input: hex(0x263152),
                ring: hex(0x4F46E5),
                chart_1: hex(0x6366F1),
                chart_2: hex(0x10B981),
                chart_3: hex(0xF59E0B),
                chart_4: hex(0x06B6D4),
                chart_5: hex(0x22C55E),
                sidebar: hex(0x121726),
                sidebar_foreground: hex(0xF4F7FB),
                sidebar_primary: hex(0x4F46E5),
                sidebar_primary_foreground: hex(0xFFFFFF),
                sidebar_accent: hex(0x1A2136),
                sidebar_accent_foreground: hex(0xF4F7FB),
                sidebar_border: hex(0x263152),
                sidebar_ring: hex(0x4F46E5),
            },
            radius: rems(0.5),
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
    fn dark_theme_uses_indigo_studio_palette() {
        let dark = Theme::dark();
        assert_eq!(dark.colors.background, hex(0x0B0E18));
        assert_eq!(dark.colors.border, hex(0x263152));
        assert_eq!(dark.colors.primary, hex(0x4F46E5));
        assert_ne!(dark.colors.background, oklch(0.0, 0.0, 0.0));
    }

    #[test]
    fn light_theme_uses_ice_white_palette() {
        let light = Theme::light();
        assert_eq!(light.colors.background, hex(0xEEF2F9));
        assert_eq!(light.colors.card, hex(0xFFFFFF));
        assert_eq!(light.colors.border, hex(0xD8E0F0));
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
