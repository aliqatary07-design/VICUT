//! Mission 5 — one-click canvas presets.
//!
//! The project stores plain `width`/`height`; these presets are the named
//! shapes the Inspector, Quick New Project and Settings defaults offer. All
//! sizes are even so MP4/yuv420p export never rejects them.

/// Named canvas shapes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AspectPreset {
    /// YouTube / landscape (`1920×1080`).
    #[default]
    Landscape16x9,
    /// TikTok / Reels / Shorts (`1080×1920`).
    Portrait9x16,
    /// Square social (`1080×1080`).
    Square1x1,
}

impl AspectPreset {
    /// `(width, height)` in pixels (always even).
    #[must_use]
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Landscape16x9 => (1920, 1080),
            Self::Portrait9x16 => (1080, 1920),
            Self::Square1x1 => (1080, 1080),
        }
    }

    /// Human label used by Inspector / New Project buttons.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape16x9 => "16:9 · YouTube",
            Self::Portrait9x16 => "9:16 · TikTok/Reels",
            Self::Square1x1 => "1:1 · Square",
        }
    }

    /// The three presets in display order.
    #[must_use]
    pub fn all() -> [Self; 3] {
        [Self::Landscape16x9, Self::Portrait9x16, Self::Square1x1]
    }

    /// Best-matching preset for a canvas (aspect within 2%), if any.
    #[must_use]
    pub fn detect(width: u32, height: u32) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let ratio = width as f64 / height as f64;
        Self::all().into_iter().find(|preset| {
            let (w, h) = preset.dimensions();
            ((w as f64 / h as f64) - ratio).abs() / ratio < 0.02
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_even_and_expected() {
        assert_eq!(AspectPreset::Landscape16x9.dimensions(), (1920, 1080));
        assert_eq!(AspectPreset::Portrait9x16.dimensions(), (1080, 1920));
        assert_eq!(AspectPreset::Square1x1.dimensions(), (1080, 1080));
        for preset in AspectPreset::all() {
            let (w, h) = preset.dimensions();
            assert!(w > 0 && h > 0 && w % 2 == 0 && h % 2 == 0, "{preset:?}");
        }
    }

    #[test]
    fn detects_exact_and_none() {
        assert_eq!(
            AspectPreset::detect(1920, 1080),
            Some(AspectPreset::Landscape16x9)
        );
        assert_eq!(
            AspectPreset::detect(1080, 1920),
            Some(AspectPreset::Portrait9x16)
        );
        assert_eq!(
            AspectPreset::detect(1080, 1080),
            Some(AspectPreset::Square1x1)
        );
        assert_eq!(
            AspectPreset::detect(1000, 1000),
            Some(AspectPreset::Square1x1)
        );
        assert_eq!(AspectPreset::detect(500, 300), None);
        assert_eq!(AspectPreset::detect(0, 0), None);
    }
}
