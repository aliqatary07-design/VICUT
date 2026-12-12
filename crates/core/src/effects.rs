//! Mission 17 — renderer-level effect stack, mirroring
//! `apps/web/src/lib/editor/{effects,fx-pipeline}.ts`.
//!
//! The stack is ordered (array order = application order). Amount semantics:
//! blur px · brightness/contrast/saturate × · grayscale 0..1 · sharpen 0..2
//! · exposure stops −3..+3 · temperature −1..+1 · tint/vignette/grain 0..1 ·
//! chroma threshold 0..1 · hsl hue −180..180° · curves/wheels/lut intensity
//! 0..1 (0 = bypass, the grade lives in params). The pixel kernels live in
//! TS (canvas); the core owns the model + validation so documents stay
//! well-formed everywhere.

/// Filter/grade kinds in stack order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EffectType {
    #[default]
    Blur,
    Brightness,
    Contrast,
    Grayscale,
    Saturate,
    Sharpen,
    Exposure,
    Temperature,
    Tint,
    Vignette,
    Grain,
    Chroma,
    Hsl,
    Curves,
    Wheels,
    Lut,
    /// Phase 2 tonal grade (amount −1..1, `0` = unchanged).
    Highlights,
    Shadows,
    Whites,
    Blacks,
    Vibrance,
}

impl EffectType {
    #[must_use]
    pub fn default_amount(self) -> f32 {
        match self {
            Self::Blur
            | Self::Grayscale
            | Self::Sharpen
            | Self::Tint
            | Self::Vignette
            | Self::Grain => 0.0,
            Self::Brightness | Self::Contrast | Self::Saturate => 1.0,
            Self::Exposure | Self::Temperature => 0.0,
            Self::Chroma => 0.4,
            Self::Hsl | Self::Curves | Self::Wheels | Self::Lut => 0.0,
            Self::Highlights | Self::Shadows | Self::Whites | Self::Blacks | Self::Vibrance => 0.0,
        }
    }

    #[must_use]
    pub fn range(self) -> (f32, f32) {
        match self {
            Self::Blur => (0.0, 50.0),
            Self::Brightness | Self::Contrast | Self::Saturate => (0.0, 2.0),
            Self::Grayscale | Self::Vignette | Self::Grain | Self::Chroma => (0.0, 1.0),
            // Tint: wash strength 0..1 (params.color) or grade shift −1..1
            // (params None) — widened range keeps wash tints valid.
            Self::Tint => (-1.0, 1.0),
            Self::Sharpen => (0.0, 2.0),
            Self::Exposure => (-3.0, 3.0),
            Self::Temperature => (-1.0, 1.0),
            Self::Highlights | Self::Shadows | Self::Whites | Self::Blacks | Self::Vibrance => {
                (-1.0, 1.0)
            }
            Self::Hsl => (-180.0, 180.0),
            Self::Curves | Self::Wheels | Self::Lut => (0.0, 1.0),
        }
    }
}

/// Layer composite blend modes (canvas gCO / CSS mix-blend-mode values).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Difference,
}

impl BlendMode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::Darken => "darken",
            Self::Lighten => "lighten",
            Self::Difference => "difference",
        }
    }
}

/// Mask primitives: fractions of the layer box + edge feather.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaskKind {
    Rect,
    Ellipse,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffectMask {
    pub kind: MaskKind,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub feather: f32,
    pub invert: bool,
    /// Phase 2 — mask rotation in degrees (`0` = axis-aligned). Older
    /// project files without the key default to `0`.
    pub rotation: f32,
}

/// Effect extras: tint wash color / chroma key color + edge softness.
/// Mission 19 adds the color extras: hsl shifts, curves maps, wheels
/// triples, LUT preset reference + inline table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectParams {
    pub color: Option<String>,
    pub smooth: Option<f32>,
    pub saturation: Option<f32>,
    pub lightness: Option<f32>,
    pub lut_preset: Option<String>,
    pub lut: Option<LutData>,
    pub curve: Option<CurveData>,
    pub wheels: Option<WheelsData>,
}

/// One curves control point (normalized 0..1 input → output).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvePoint {
    pub x: f32,
    pub y: f32,
}

/// Per-channel curves maps (each present channel needs ≥2 points with
/// strictly increasing `x`; at least one channel required).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveData {
    pub master: Vec<CurvePoint>,
    pub r: Vec<CurvePoint>,
    pub g: Vec<CurvePoint>,
    pub b: Vec<CurvePoint>,
}

/// Lift/gamma/gain triples, one offset per RGB channel (−1..1).
#[derive(Clone, Debug, PartialEq)]
pub struct WheelsData {
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
}

/// Inline 3D LUT (`size` per axis, `size^3 × 3` floats, red-fastest).
#[derive(Clone, Debug, PartialEq)]
pub struct LutData {
    pub size: u32,
    pub table: Vec<f32>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub id: String,
    pub effect_type: EffectType,
    /// Primary scalar (see [`EffectType`] for per-type semantics).
    pub amount: f32,
    /// Effect strength 0..1 (`None` = 1).
    pub opacity: Option<f32>,
    /// Where the effect applies (`None` = everywhere).
    pub mask: Option<EffectMask>,
    /// Extras (tint/chroma colors, chroma softness).
    pub params: Option<EffectParams>,
}

fn valid_hex_color(color: &str) -> bool {
    color.len() == 7
        && color.as_bytes()[0] == b'#'
        && color[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// Full entry validation (amount range, opacity, mask, params).
#[must_use]
pub fn validate_effect(effect: &Effect) -> bool {
    if effect.id.trim().is_empty() {
        return false;
    }
    let (min, max) = effect.effect_type.range();
    if !effect.amount.is_finite() || effect.amount < min || effect.amount > max {
        return false;
    }
    if let Some(opacity) = effect.opacity {
        if !opacity.is_finite() || opacity < 0.0 || opacity > 1.0 {
            return false;
        }
    }
    if let Some(mask) = &effect.mask {
        for v in [mask.x, mask.y, mask.w, mask.h, mask.feather] {
            if !v.is_finite() || v < 0.0 || v > 1.0 {
                return false;
            }
        }
        if mask.w <= 0.0 || mask.h <= 0.0 {
            return false;
        }
        if !mask.rotation.is_finite() || !(-1080.0..=1080.0).contains(&mask.rotation) {
            return false;
        }
    }
    if let Some(params) = &effect.params {
        if let Some(color) = &params.color {
            if !valid_hex_color(color) {
                return false;
            }
        }
        if let Some(smooth) = params.smooth {
            if !smooth.is_finite() || smooth < 0.0 || smooth > 0.5 {
                return false;
            }
        }
        if let Some(saturation) = params.saturation {
            if effect.effect_type != EffectType::Hsl
                || !saturation.is_finite()
                || saturation < -1.0
                || saturation > 1.0
            {
                return false;
            }
        }
        if let Some(lightness) = params.lightness {
            if effect.effect_type != EffectType::Hsl
                || !lightness.is_finite()
                || lightness < -1.0
                || lightness > 1.0
            {
                return false;
            }
        }
        if let Some(curve) = &params.curve {
            if effect.effect_type != EffectType::Curves || !valid_curve_data(curve) {
                return false;
            }
        }
        if let Some(wheels) = &params.wheels {
            if effect.effect_type != EffectType::Wheels || !valid_wheels_data(wheels) {
                return false;
            }
        }
        if let Some(preset) = &params.lut_preset {
            if effect.effect_type != EffectType::Lut
                || preset.trim().is_empty()
                || !is_known_lut_preset(preset)
            {
                return false;
            }
        }
        if let Some(lut) = &params.lut {
            if effect.effect_type != EffectType::Lut || !valid_lut_data(lut) {
                return false;
            }
        }
    }
    // Data-driven grades are bypassed at amount 0; above 0 the grade data
    // IS the effect, so it must be present (validity checked above).
    if effect.amount != 0.0 {
        let params = effect.params.as_ref();
        let has_data = match effect.effect_type {
            EffectType::Curves => params.and_then(|p| p.curve.as_ref()).is_some(),
            EffectType::Wheels => params.and_then(|p| p.wheels.as_ref()).is_some(),
            EffectType::Lut => params.is_some_and(|p| p.lut_preset.is_some() || p.lut.is_some()),
            _ => true,
        };
        if !has_data {
            return false;
        }
    }
    true
}

/// Mission 5 — one coherent color-grade intent (Inspector sliders, preview
/// pixel pass and export filter graph all read this, so they cannot drift).
/// Identity: exposure `0`, brightness/contrast/saturation `1`,
/// temperature `0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorGrade {
    /// Stops, `-3.0 ..= 3.0`.
    pub exposure: f32,
    /// Multiplier, `0.0 ..= 2.0` (`1` = unchanged).
    pub brightness: f32,
    /// Multiplier, `0.0 ..= 2.0` (`1` = unchanged).
    pub contrast: f32,
    /// Multiplier, `0.0 ..= 2.0` (`1` = unchanged).
    pub saturation: f32,
    /// `-1.0` (cool) ..= `1.0` (warm), `0` = unchanged.
    pub temperature: f32,
    /// Phase 2 tonal controls, `-1.0 ..= 1.0` each (`0` = unchanged):
    /// lift/cut the bright tonal range without moving midtones.
    pub highlights: f32,
    /// Dark tonal range counterpart of [`Self::highlights`].
    pub shadows: f32,
    /// White-point remap (endpoint compression toward 1).
    pub whites: f32,
    /// Black-point remap (endpoint compression toward 0).
    pub blacks: f32,
    /// Saturation weighted by undersaturation (protects skin tones).
    pub vibrance: f32,
    /// `-1.0` (green) ..= `1.0` (magenta), `0` = unchanged. Distinct from a
    /// wash-tint effect (which carries `params.color`); only param-less
    /// tint entries fold into the grade.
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
    /// True when every control sits at its identity value.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        (self.exposure - 0.0).abs() < 1e-6
            && (self.brightness - 1.0).abs() < 1e-6
            && (self.contrast - 1.0).abs() < 1e-6
            && (self.saturation - 1.0).abs() < 1e-6
            && (self.temperature - 0.0).abs() < 1e-6
            && self.highlights.abs() < 1e-6
            && self.shadows.abs() < 1e-6
            && self.whites.abs() < 1e-6
            && self.blacks.abs() < 1e-6
            && self.vibrance.abs() < 1e-6
            && self.tint.abs() < 1e-6
    }

    /// Clamp every slider into its documented range (UI-safe).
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

    /// Shape validation (finite + in range).
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let finite = [
            self.exposure,
            self.brightness,
            self.contrast,
            self.saturation,
            self.temperature,
            self.highlights,
            self.shadows,
            self.whites,
            self.blacks,
            self.vibrance,
            self.tint,
        ]
        .iter()
        .all(|v| v.is_finite());
        finite && self.clamped() == *self
    }

    /// Materialise the grade as a filter stack (non-identity entries only,
    /// in a fixed order). `prefix` keeps effect ids unique per clip.
    #[must_use]
    pub fn to_effects(&self, prefix: &str) -> Vec<Effect> {
        let grade = self.clamped();
        let mut effects = Vec::new();
        let mut push = |effect_type: EffectType, amount: f32| {
            effects.push(Effect {
                id: format!("{prefix}-{}", effect_type_slug(effect_type)),
                effect_type,
                amount,
                opacity: None,
                mask: None,
                params: None,
            });
        };
        if (grade.exposure - 0.0).abs() > 1e-6 {
            push(EffectType::Exposure, grade.exposure);
        }
        if (grade.brightness - 1.0).abs() > 1e-6 {
            push(EffectType::Brightness, grade.brightness);
        }
        if (grade.contrast - 1.0).abs() > 1e-6 {
            push(EffectType::Contrast, grade.contrast);
        }
        if (grade.saturation - 1.0).abs() > 1e-6 {
            push(EffectType::Saturate, grade.saturation);
        }
        if (grade.temperature - 0.0).abs() > 1e-6 {
            push(EffectType::Temperature, grade.temperature);
        }
        if grade.highlights.abs() > 1e-6 {
            push(EffectType::Highlights, grade.highlights);
        }
        if grade.shadows.abs() > 1e-6 {
            push(EffectType::Shadows, grade.shadows);
        }
        if grade.whites.abs() > 1e-6 {
            push(EffectType::Whites, grade.whites);
        }
        if grade.blacks.abs() > 1e-6 {
            push(EffectType::Blacks, grade.blacks);
        }
        if grade.vibrance.abs() > 1e-6 {
            push(EffectType::Vibrance, grade.vibrance);
        }
        if grade.tint.abs() > 1e-6 {
            push(EffectType::Tint, grade.tint);
        }
        effects
    }

    /// Read the grade back from a stack (last entry of each type wins, which
    /// matches "stack order = application order" when the grade is appended).
    #[must_use]
    pub fn from_effects(effects: &[Effect]) -> Self {
        let mut grade = ColorGrade::default();
        for effect in effects {
            match effect.effect_type {
                EffectType::Exposure => grade.exposure = effect.amount,
                EffectType::Brightness => grade.brightness = effect.amount,
                EffectType::Contrast => grade.contrast = effect.amount,
                EffectType::Saturate => grade.saturation = effect.amount,
                EffectType::Temperature => grade.temperature = effect.amount,
                EffectType::Highlights => grade.highlights = effect.amount,
                EffectType::Shadows => grade.shadows = effect.amount,
                EffectType::Whites => grade.whites = effect.amount,
                EffectType::Blacks => grade.blacks = effect.amount,
                EffectType::Vibrance => grade.vibrance = effect.amount,
                // Param-less tint folds into the grade; a wash tint carries
                // `params.color` and must not (existing project behavior).
                EffectType::Tint if effect.params.is_none() => grade.tint = effect.amount,
                _ => {}
            }
        }
        grade.clamped()
    }
}

/// Stable slug used in grade effect ids (matches `project_file` keys).
#[must_use]
pub fn effect_type_slug(effect_type: EffectType) -> &'static str {
    match effect_type {
        EffectType::Blur => "blur",
        EffectType::Brightness => "brightness",
        EffectType::Contrast => "contrast",
        EffectType::Grayscale => "grayscale",
        EffectType::Saturate => "saturate",
        EffectType::Sharpen => "sharpen",
        EffectType::Exposure => "exposure",
        EffectType::Temperature => "temperature",
        EffectType::Tint => "tint",
        EffectType::Vignette => "vignette",
        EffectType::Grain => "grain",
        EffectType::Chroma => "chroma",
        EffectType::Hsl => "hsl",
        EffectType::Curves => "curves",
        EffectType::Wheels => "wheels",
        EffectType::Lut => "lut",
        EffectType::Highlights => "highlights",
        EffectType::Shadows => "shadows",
        EffectType::Whites => "whites",
        EffectType::Blacks => "blacks",
        EffectType::Vibrance => "vibrance",
    }
}

fn valid_curve_channel(points: &[CurvePoint]) -> bool {
    if points.len() < 2 || points.len() > 64 {
        return false;
    }
    let mut prev = f32::NEG_INFINITY;
    for p in points {
        if !p.x.is_finite() || !p.y.is_finite() || p.x < 0.0 || p.x > 1.0 || p.y < 0.0 || p.y > 1.0
        {
            return false;
        }
        if !(p.x > prev) {
            return false;
        }
        prev = p.x;
    }
    true
}

fn valid_curve_data(curve: &CurveData) -> bool {
    let channels = [&curve.master, &curve.r, &curve.g, &curve.b];
    if channels.iter().all(|c| c.is_empty()) {
        return false;
    }
    channels
        .iter()
        .filter(|c| !c.is_empty())
        .all(|c| valid_curve_channel(c))
}

fn valid_wheel_triple(triple: &[f32; 3]) -> bool {
    triple
        .iter()
        .all(|v| v.is_finite() && *v >= -1.0 && *v <= 1.0)
}

fn valid_wheels_data(wheels: &WheelsData) -> bool {
    valid_wheel_triple(&wheels.lift)
        && valid_wheel_triple(&wheels.gamma)
        && valid_wheel_triple(&wheels.gain)
}

/// Known built-in LUT preset ids (mirrors the TS `LUT_PRESETS`).
#[must_use]
pub fn is_known_lut_preset(id: &str) -> bool {
    matches!(
        id,
        "identity" | "warm" | "cool" | "noir" | "sepia" | "teal-orange"
    )
}

fn valid_lut_data(lut: &LutData) -> bool {
    if lut.size < 2 || lut.size > 64 {
        return false;
    }
    if lut.table.len() != lut.size as usize * lut.size as usize * lut.size as usize * 3 {
        return false;
    }
    lut.table.iter().all(|v| v.is_finite())
}

/// CSS filter string for the legacy five (`ctx.filter`-compatible).
#[must_use]
pub fn to_css_filter(effects: &[Effect]) -> String {
    let mut parts = Vec::new();
    for effect in effects {
        if effect.amount == effect.effect_type.default_amount() {
            continue;
        }
        match effect.effect_type {
            EffectType::Blur => parts.push(format!("blur({}px)", effect.amount)),
            EffectType::Brightness => parts.push(format!("brightness({})", effect.amount)),
            EffectType::Contrast => parts.push(format!("contrast({})", effect.amount)),
            EffectType::Grayscale => parts.push(format!("grayscale({})", effect.amount)),
            EffectType::Saturate => parts.push(format!("saturate({})", effect.amount)),
            _ => {}
        }
    }
    if parts.is_empty() {
        "none".to_string()
    } else {
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(effect_type: EffectType, amount: f32) -> Effect {
        Effect {
            id: "e".into(),
            effect_type,
            amount,
            opacity: None,
            mask: None,
            params: None,
        }
    }

    #[test]
    fn skips_defaults_and_formats_active() {
        assert_eq!(to_css_filter(&[]), "none");
        assert_eq!(to_css_filter(&[effect(EffectType::Blur, 0.0)]), "none");
        assert_eq!(to_css_filter(&[effect(EffectType::Blur, 4.0)]), "blur(4px)");
        // Pixel-only effects contribute nothing to the CSS string.
        assert_eq!(to_css_filter(&[effect(EffectType::Vignette, 0.8)]), "none");
    }

    #[test]
    fn validates_ranges_masks_and_params() {
        assert!(validate_effect(&effect(EffectType::Exposure, 1.5)));
        assert!(!validate_effect(&effect(EffectType::Exposure, 9.0)));
        assert!(!validate_effect(&effect(EffectType::Temperature, -2.0)));
        let mut bad = effect(EffectType::Tint, 0.5);
        bad.opacity = Some(2.0);
        assert!(!validate_effect(&bad));
        let mut masked = effect(EffectType::Blur, 2.0);
        masked.mask = Some(EffectMask {
            kind: MaskKind::Ellipse,
            x: 0.25,
            y: 0.25,
            w: 0.5,
            h: 0.5,
            feather: 0.1,
            invert: false,
            rotation: 0.0,
        });
        assert!(validate_effect(&masked));
        masked.mask.as_mut().unwrap().feather = 5.0;
        assert!(!validate_effect(&masked));
        let mut chroma = effect(EffectType::Chroma, 0.4);
        chroma.params = Some(EffectParams {
            color: Some("#00ff00".into()),
            smooth: Some(0.2),
            ..Default::default()
        });
        assert!(validate_effect(&chroma));
        chroma.params.as_mut().unwrap().color = Some("green".into());
        assert!(!validate_effect(&chroma));
        assert_eq!(BlendMode::Overlay.as_str(), "overlay");
    }

    #[test]
    fn color_grade_roundtrips_through_effects() {
        assert!(ColorGrade::default().is_identity());
        assert!(ColorGrade::default().to_effects("c").is_empty());
        let grade = ColorGrade {
            exposure: 0.5,
            brightness: 1.2,
            contrast: 0.9,
            saturation: 1.4,
            temperature: -0.3,
            highlights: 0.4,
            shadows: -0.3,
            whites: 0.2,
            blacks: -0.1,
            vibrance: 0.5,
            tint: -0.2,
        };
        assert!(grade.is_valid());
        let stack = grade.to_effects("c");
        assert_eq!(stack.len(), 11, "{stack:?}");
        assert!(stack.iter().all(validate_effect));
        assert_eq!(stack[0].id, "c-exposure");
        assert_eq!(ColorGrade::from_effects(&stack), grade);
    }

    #[test]
    fn color_grade_clamps_and_rejects_non_finite() {
        let wild = ColorGrade {
            exposure: 99.0,
            brightness: -3.0,
            contrast: 12.0,
            saturation: 0.0,
            temperature: 4.0,
            highlights: 5.0,
            shadows: -5.0,
            whites: 2.0,
            blacks: -2.0,
            vibrance: 9.0,
            tint: -9.0,
        };
        let clamped = wild.clamped();
        assert_eq!(
            clamped,
            ColorGrade {
                exposure: 3.0,
                brightness: 0.0,
                contrast: 2.0,
                saturation: 0.0,
                temperature: 1.0,
                highlights: 1.0,
                shadows: -1.0,
                whites: 1.0,
                blacks: -1.0,
                vibrance: 1.0,
                tint: -1.0,
            }
        );
        assert!(!wild.is_valid());
        let nan = ColorGrade {
            exposure: f32::NAN,
            ..Default::default()
        };
        assert!(!nan.is_valid());
    }

    #[test]
    fn effect_slugs_cover_every_type() {
        let all = [
            EffectType::Blur,
            EffectType::Brightness,
            EffectType::Contrast,
            EffectType::Grayscale,
            EffectType::Saturate,
            EffectType::Sharpen,
            EffectType::Exposure,
            EffectType::Temperature,
            EffectType::Tint,
            EffectType::Vignette,
            EffectType::Grain,
            EffectType::Chroma,
            EffectType::Hsl,
            EffectType::Curves,
            EffectType::Wheels,
            EffectType::Lut,
            EffectType::Highlights,
            EffectType::Shadows,
            EffectType::Whites,
            EffectType::Blacks,
            EffectType::Vibrance,
        ];
        for effect_type in all {
            let slug = effect_type_slug(effect_type);
            assert!(!slug.is_empty() && slug.chars().all(|c| c.is_ascii_lowercase()));
        }
    }

    #[test]
    fn validates_color_grades() {
        // HSL shifts live in −1..1 and only on hsl.
        let mut hsl = effect(EffectType::Hsl, 90.0);
        assert!(validate_effect(&hsl));
        hsl.params = Some(EffectParams {
            saturation: Some(0.5),
            ..Default::default()
        });
        assert!(validate_effect(&hsl));
        hsl.params.as_mut().unwrap().saturation = Some(2.0);
        assert!(!validate_effect(&hsl));
        let mut misplaced = effect(EffectType::Blur, 1.0);
        misplaced.params = Some(EffectParams {
            lightness: Some(0.1),
            ..Default::default()
        });
        assert!(!validate_effect(&misplaced));
        // Curves need a shaped channel map.
        let mut curves = effect(EffectType::Curves, 1.0);
        assert!(!validate_effect(&curves));
        curves.params = Some(EffectParams {
            curve: Some(CurveData {
                master: vec![CurvePoint { x: 0.0, y: 0.0 }, CurvePoint { x: 1.0, y: 1.0 }],
                ..Default::default()
            }),
            ..Default::default()
        });
        assert!(validate_effect(&curves));
        curves
            .params
            .as_mut()
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .master[1]
            .x = 0.0;
        assert!(!validate_effect(&curves));
        // Wheels need finite triples in −1..1.
        let mut wheels = effect(EffectType::Wheels, 1.0);
        wheels.params = Some(EffectParams {
            wheels: Some(WheelsData {
                lift: [0.1, 0.0, -0.1],
                gamma: [0.0; 3],
                gain: [0.0; 3],
            }),
            ..Default::default()
        });
        assert!(validate_effect(&wheels));
        wheels
            .params
            .as_mut()
            .unwrap()
            .wheels
            .as_mut()
            .unwrap()
            .gain[0] = 5.0;
        assert!(!validate_effect(&wheels));
        // LUT presets must be known; inline tables must match size^3×3.
        let mut lut = effect(EffectType::Lut, 1.0);
        lut.params = Some(EffectParams {
            lut_preset: Some("noir".into()),
            ..Default::default()
        });
        assert!(validate_effect(&lut));
        lut.params.as_mut().unwrap().lut_preset = Some("vaporwave".into());
        assert!(!validate_effect(&lut));
        lut.params = Some(EffectParams {
            lut: Some(LutData {
                size: 2,
                table: vec![0.0; 2 * 2 * 2 * 3],
                title: None,
            }),
            ..Default::default()
        });
        assert!(validate_effect(&lut));
        lut.params
            .as_mut()
            .unwrap()
            .lut
            .as_mut()
            .unwrap()
            .table
            .pop();
        assert!(!validate_effect(&lut));
        // New defaults and ranges.
        assert_eq!(EffectType::Hsl.default_amount(), 0.0);
        assert_eq!(EffectType::Hsl.range(), (-180.0, 180.0));
        assert_eq!(EffectType::Curves.range(), (0.0, 1.0));
        assert!(is_known_lut_preset("sepia"));
        assert!(!is_known_lut_preset("sepia-v2"));
    }
}
