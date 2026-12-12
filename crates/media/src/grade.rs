//! Color grading shared by the preview pixel pass.
//!
//! Mirrors `vicut_core::ColorGrade` field-for-field so the desktop can hand
//! a clip's grade straight to the compositor; the FFmpeg export path builds
//! its `eq` / `colortemperature` chain from the same numbers, which keeps
//! preview and export visually in sync.

use crate::decode::DecodedFrame;

/// Exposure (stops), brightness/contrast/saturation multipliers,
/// temperature (`-1` cool … `1` warm), and the Phase 2 tonal controls
/// (`-1..=1`, identity `0`). Identity = `0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorGrade {
    pub exposure: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub vibrance: f32,
    pub tint: f32,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            brightness: 1.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            vibrance: 0.0,
            tint: 0.0,
        }
    }
}

impl ColorGrade {
    #[must_use]
    pub fn is_identity(&self) -> bool {
        (self.exposure).abs() < 1e-6
            && (self.brightness - 1.0).abs() < 1e-6
            && (self.contrast - 1.0).abs() < 1e-6
            && (self.saturation - 1.0).abs() < 1e-6
            && (self.temperature).abs() < 1e-6
            && self.highlights.abs() < 1e-6
            && self.shadows.abs() < 1e-6
            && self.whites.abs() < 1e-6
            && self.blacks.abs() < 1e-6
            && self.vibrance.abs() < 1e-6
            && self.tint.abs() < 1e-6
    }

    /// Convert to the canonical core grade (single math source in
    /// `vicut-engine-api::grade_pixel`).
    #[must_use]
    pub fn to_core(&self) -> vicut_core::ColorGrade {
        vicut_core::ColorGrade {
            exposure: self.exposure,
            brightness: self.brightness,
            contrast: self.contrast,
            saturation: self.saturation,
            temperature: self.temperature,
            highlights: self.highlights,
            shadows: self.shadows,
            whites: self.whites,
            blacks: self.blacks,
            vibrance: self.vibrance,
            tint: self.tint,
        }
    }

    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            exposure: self.exposure.clamp(-3.0, 3.0),
            brightness: self.brightness.clamp(0.0, 2.0),
            contrast: self.contrast.clamp(0.0, 2.0),
            saturation: self.saturation.clamp(0.0, 2.0),
            temperature: self.temperature.clamp(-1.0, 1.0),
            highlights: self.highlights.clamp(-1.0, 1.0),
            shadows: self.shadows.clamp(-1.0, 1.0),
            whites: self.whites.clamp(-1.0, 1.0),
            blacks: self.blacks.clamp(-1.0, 1.0),
            vibrance: self.vibrance.clamp(-1.0, 1.0),
            tint: self.tint.clamp(-1.0, 1.0),
        }
    }
}

/// Apply `grade` to every pixel of `frame` in place (BGRA, alpha untouched).
/// Identity grades return immediately.
pub fn apply_color_grade(frame: &mut DecodedFrame, grade: &ColorGrade) {
    let grade = grade.clamped();
    if grade.is_identity() {
        return;
    }
    // Single canonical math source shared with the GPU compositor.
    vicut_engine_api::apply_grade_bgra(&mut frame.bgra, &grade.to_core());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(pixels: &[[u8; 4]]) -> DecodedFrame {
        DecodedFrame {
            width: pixels.len() as u32,
            height: 1,
            bgra: pixels.concat(),
        }
    }

    #[test]
    fn identity_is_a_no_op() {
        let mut f = frame(&[[10, 20, 30, 255]]);
        apply_color_grade(&mut f, &ColorGrade::default());
        assert_eq!(f.bgra, vec![10, 20, 30, 255]);
    }

    #[test]
    fn exposure_and_brightness_scale_channels() {
        let mut f = frame(&[[100, 100, 100, 255]]);
        apply_color_grade(
            &mut f,
            &ColorGrade {
                exposure: 1.0, // ×2
                ..Default::default()
            },
        );
        assert_eq!(&f.bgra[..3], &[200, 200, 200]);
        assert_eq!(f.bgra[3], 255);
    }

    #[test]
    fn zero_saturation_makes_grey() {
        let mut f = frame(&[[0, 0, 255, 255]]); // pure red in BGRA
        apply_color_grade(
            &mut f,
            &ColorGrade {
                saturation: 0.0,
                ..Default::default()
            },
        );
        assert_eq!(f.bgra[0], f.bgra[1]);
        assert_eq!(f.bgra[1], f.bgra[2]);
    }

    #[test]
    fn temperature_warms_red_and_cools_blue() {
        let mut warm = frame(&[[128, 128, 128, 255]]);
        apply_color_grade(
            &mut warm,
            &ColorGrade {
                temperature: 1.0,
                ..Default::default()
            },
        );
        assert!(warm.bgra[2] > 128, "red up: {:?}", &warm.bgra[..3]);
        assert!(warm.bgra[0] < 128, "blue down: {:?}", &warm.bgra[..3]);
    }
}
