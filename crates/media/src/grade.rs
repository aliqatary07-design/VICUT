//! Color grading shared by the preview pixel pass.
//!
//! Mirrors `vicut_core::ColorGrade` field-for-field so the desktop can hand
//! a clip's grade straight to the compositor; the FFmpeg export path builds
//! its `eq` / `colortemperature` chain from the same numbers, which keeps
//! preview and export visually in sync.

use crate::decode::DecodedFrame;

/// Exposure (stops), brightness/contrast/saturation multipliers and
/// temperature (`-1` cool … `1` warm). Identity = `0, 1, 1, 1, 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorGrade {
    pub exposure: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub temperature: f32,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            brightness: 1.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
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
    }

    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            exposure: self.exposure.clamp(-3.0, 3.0),
            brightness: self.brightness.clamp(0.0, 2.0),
            contrast: self.contrast.clamp(0.0, 2.0),
            saturation: self.saturation.clamp(0.0, 2.0),
            temperature: self.temperature.clamp(-1.0, 1.0),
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
    let gain = grade.exposure.exp2() * grade.brightness;
    let contrast = grade.contrast;
    let saturation = grade.saturation;
    let warm = grade.temperature * 60.0;
    for px in frame.bgra.chunks_exact_mut(4) {
        let mut b = px[0] as f32;
        let mut g = px[1] as f32;
        let mut r = px[2] as f32;
        // Exposure + brightness gain.
        r *= gain;
        g *= gain;
        b *= gain;
        // Contrast around mid-grey.
        r = (r - 128.0) * contrast + 128.0;
        g = (g - 128.0) * contrast + 128.0;
        b = (b - 128.0) * contrast + 128.0;
        // Saturation around Rec.601 luma.
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        r = luma + (r - luma) * saturation;
        g = luma + (g - luma) * saturation;
        b = luma + (b - luma) * saturation;
        // Temperature: warm shifts red up / blue down, cool the reverse.
        r += warm;
        b -= warm;
        px[0] = b.clamp(0.0, 255.0).round() as u8;
        px[1] = g.clamp(0.0, 255.0).round() as u8;
        px[2] = r.clamp(0.0, 255.0).round() as u8;
    }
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
