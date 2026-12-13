use super::*;
use vicut_core::{BlendMode, MaskKind, MediaTime, TransitionDirection, TransitionType};
use vicut_engine_api::{
    CanvasSize, CompositeLayer, Compositor, EngineError, EngineResult, Lut3d, Scopes, VideoFrame,
    grade_pixel,
};

/// CPU reference compositor over BGRA frames (see crate docs for the
/// canonical layer order it implements).
#[derive(Clone, Copy, Debug, Default)]
pub struct ReferenceCompositor;

fn layer_frame_len(layer: &CompositeLayer) -> EngineResult<usize> {
    (layer.frame.width as usize)
        .checked_mul(layer.frame.height as usize)
        .and_then(|n| n.checked_mul(4))
        .filter(|&expected| expected == layer.frame.bgra.len())
        .ok_or(EngineError::FrameLengthMismatch {
            expected: (layer.frame.width as usize)
                .checked_mul(layer.frame.height as usize)
                .and_then(|n| n.checked_mul(4))
                .unwrap_or(usize::MAX),
            actual: layer.frame.bgra.len(),
        })
}

/// Effective (transform, opacity factor) after folding the
/// Rust-side transition kinds (Slide/Push offset, Zoom scale +
/// fade, CrossDissolve/Fade opacity) — shared by CPU and wgpu so
/// both paths apply identical geometry.
pub(crate) fn effective_transform(
    layer: &CompositeLayer,
    canvas: CanvasSize,
) -> (vicut_engine_api::LayerTransform, f32) {
    let mut transform = layer.transform;
    let mut factor = 1.0f32;
    if let Some(transition) = layer.transition {
        let p = transition.progress;
        match transition.kind {
            TransitionType::CrossDissolve => factor *= p,
            TransitionType::Fade => {
                // Dip: incoming fades in over the second half.
                let t = ((p - 0.5) * 2.0).clamp(0.0, 1.0);
                factor *= t * t * (3.0 - 2.0 * t);
            }
            TransitionType::Slide => {
                let remaining = 1.0 - p;
                match transition.direction {
                    TransitionDirection::Left => transform.pos_x -= remaining * canvas.width as f32,
                    TransitionDirection::Right => {
                        transform.pos_x += remaining * canvas.width as f32
                    }
                    TransitionDirection::Up => transform.pos_y += remaining * canvas.height as f32,
                    TransitionDirection::Down => {
                        transform.pos_y -= remaining * canvas.height as f32
                    }
                }
            }
            TransitionType::Zoom => {
                let zoom = 1.0 - 0.3 * (1.0 - p);
                transform.scale_x *= zoom;
                transform.scale_y *= zoom;
                factor *= 0.2 + 0.8 * p;
            }
            TransitionType::Wipe | TransitionType::Blur => {}
        }
    }
    (transform, factor)
}

/// Bilinear sample of straight-alpha BGRA at continuous pixel-center
/// coordinates `(u, v)` (texel `i` center at `i`), clamp-to-edge —
/// mirrors GPU `textureSampleLevel` with a clamp sampler.
fn sample_bilinear(frame: &VideoFrame, u: f32, v: f32) -> (f32, f32, f32, f32) {
    let max_x = frame.width.saturating_sub(1) as f32;
    let max_y = frame.height.saturating_sub(1) as f32;
    let x0 = u.floor().clamp(0.0, max_x) as i32;
    let y0 = v.floor().clamp(0.0, max_y) as i32;
    let x1 = (x0 + 1).min(frame.width as i32 - 1).max(0);
    let y1 = (y0 + 1).min(frame.height as i32 - 1).max(0);
    let fx = (u - x0 as f32).clamp(0.0, 1.0);
    let fy = (v - y0 as f32).clamp(0.0, 1.0);
    let px = |x: i32, y: i32| -> (f32, f32, f32, f32) {
        let i = (y as usize * frame.width as usize + x as usize) * 4;
        (
            frame.bgra[i + 2] as f32 / 255.0,
            frame.bgra[i + 1] as f32 / 255.0,
            frame.bgra[i] as f32 / 255.0,
            frame.bgra[i + 3] as f32 / 255.0,
        )
    };
    let (r00, g00, b00, a00) = px(x0, y0);
    let (r10, g10, b10, a10) = px(x1, y0);
    let (r01, g01, b01, a01) = px(x0, y1);
    let (r11, g11, b11, a11) = px(x1, y1);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    (
        lerp(lerp(r00, r10, fx), lerp(r01, r11, fx), fy),
        lerp(lerp(g00, g10, fx), lerp(g01, g11, fx), fy),
        lerp(lerp(b00, b10, fx), lerp(b01, b11, fx), fy),
        lerp(lerp(a00, a10, fx), lerp(a01, a11, fx), fy),
    )
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Trilinear LUT sample with 8-bit quantized values (both paths
/// quantize so CPU == GPU within ±1). Data layout: red fastest.
fn lut_trilinear(lut: &Lut3d, r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let size = lut.size as f32;
    let at = |ri: usize, gi: usize, bi: usize| -> (f32, f32, f32) {
        let i = (((bi * lut.size as usize) + gi) * lut.size as usize + ri) * 3;
        (
            (lut.data[i].clamp(0.0, 1.0) * 255.0).round() as u32 as f32 / 255.0,
            (lut.data[i + 1].clamp(0.0, 1.0) * 255.0).round() as u32 as f32 / 255.0,
            (lut.data[i + 2].clamp(0.0, 1.0) * 255.0).round() as u32 as f32 / 255.0,
        )
    };
    let axis = |v: f32| -> (usize, usize, f32) {
        let p = (v.clamp(0.0, 1.0) * (size - 1.0)).max(0.0);
        let lo = p.floor() as usize;
        let hi = (lo + 1).min(lut.size as usize - 1);
        (lo, hi, p - lo as f32)
    };
    let (r0, r1, fr) = axis(r);
    let (g0, g1, fg) = axis(g);
    let (b0, b1, fb) = axis(b);
    let lerp3 = |a: (f32, f32, f32), b: (f32, f32, f32), t: f32| -> (f32, f32, f32) {
        (
            a.0 + (b.0 - a.0) * t,
            a.1 + (b.1 - a.1) * t,
            a.2 + (b.2 - a.2) * t,
        )
    };
    let c00 = lerp3(at(r0, g0, b0), at(r1, g0, b0), fr);
    let c10 = lerp3(at(r0, g1, b0), at(r1, g1, b0), fr);
    let c01 = lerp3(at(r0, g0, b1), at(r1, g0, b1), fr);
    let c11 = lerp3(at(r0, g1, b1), at(r1, g1, b1), fr);
    lerp3(lerp3(c00, c10, fg), lerp3(c01, c11, fg), fb)
}

impl ReferenceCompositor {
    /// Composite plus scopes for the scopes-enabled fallback path
    /// (CPU parity with the wgpu compute scopes).
    pub fn composite_with_scopes(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: &vicut_core::ColorGrade,
    ) -> EngineResult<(VideoFrame, Scopes)> {
        let frame = self.composite_with_adjustment(layers, canvas, at, adjustment)?;
        Ok((frame.clone(), compute_scopes(&frame)))
    }
}

pub(crate) fn validate_layer(layer: &CompositeLayer) -> EngineResult<()> {
    if !layer.opacity.is_finite() || !(0.0..=1.0).contains(&layer.opacity) {
        return Err(EngineError::InvalidArgument(
            "layer opacity must be finite and in 0..=1",
        ));
    }
    layer.transform.validate()?;
    if !layer.grade.is_valid() {
        return Err(EngineError::InvalidArgument(
            "color grade must be finite and in range",
        ));
    }
    if let Some(lut) = &layer.lut {
        lut.validate()?;
    }
    if let Some(mask) = layer.mask {
        mask.validate()?;
    }
    if let Some(chroma) = layer.chroma {
        chroma.validate()?;
    }
    if let Some(transition) = layer.transition {
        transition.validate()?;
    }
    let _ = layer_frame_len(layer)?;
    Ok(())
}

impl Compositor for ReferenceCompositor {
    fn composite(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
    ) -> EngineResult<VideoFrame> {
        canvas.validate()?;
        let expected_len = canvas.byte_len()?;
        // Bounded allocation: validate() enforces the engine pixel
        // ceiling, and try_reserve turns any residual allocation
        // failure into a typed error instead of a panic.
        let mut out: Vec<u8> = Vec::new();
        out.try_reserve_exact(expected_len)
            .map_err(|_| EngineError::InvalidArgument("frame allocation failed for canvas size"))?;
        out.resize(expected_len, 0);

        let cw = canvas.width as f32;
        let ch = canvas.height as f32;

        for layer in layers {
            validate_layer(layer)?;

            let (transform, transition_factor) = effective_transform(layer, canvas);
            let src_w = layer.frame.width as f32;
            let src_h = layer.frame.height as f32;
            let crop_w = src_w * (1.0 - transform.crop_left - transform.crop_right);
            let crop_h = src_h * (1.0 - transform.crop_top - transform.crop_bottom);
            let anchor_px = (transform.anchor_x * crop_w, transform.anchor_y * crop_h);
            let crop_origin = (transform.crop_left * src_w, transform.crop_top * src_h);
            let (sin, cos) = transform.rotation_deg.to_radians().sin_cos();
            let blur_radius = match layer.transition {
                Some(t) if t.kind == TransitionType::Blur => t.progress * 12.0,
                _ => 0.0,
            };

            // Inverse-map sampler: canvas continuous coords ->
            // (r,g,b,a) straight alpha + cropped-frame coords.
            let sample_at = |cx: f32, cy: f32| -> (f32, f32, f32, f32, f32, f32) {
                let dx = cx - transform.pos_x;
                let dy = cy - transform.pos_y;
                let lx = (cos * dx + sin * dy) / transform.scale_x;
                let ly = (-sin * dx + cos * dy) / transform.scale_y;
                let mut sx = lx + anchor_px.0;
                let mut sy = ly + anchor_px.1;
                if transform.flip_h {
                    sx = crop_w - sx;
                }
                if transform.flip_v {
                    sy = crop_h - sy;
                }
                let (r, g, b, a) = sample_bilinear(
                    &layer.frame,
                    crop_origin.0 + sx - 0.5,
                    crop_origin.1 + sy - 0.5,
                );
                (r, g, b, a, sx, sy)
            };

            for y in 0..canvas.height {
                for x in 0..canvas.width {
                    let cx = x as f32 + 0.5;
                    let cy = y as f32 + 0.5;
                    let i = (y as usize * canvas.width as usize + x as usize) * 4;

                    // Transition Blur: 9-tap box blur (canvas-space taps).
                    let (mut sr, mut sg, mut sb, sa, lsx, lsy) = if blur_radius > 0.0 {
                        let (mut ar, mut ag, mut ab, mut aa) = (0.0, 0.0, 0.0, 0.0);
                        for oy in -1..=1 {
                            for ox in -1..=1 {
                                let (r, g, b, a, _, _) = sample_at(
                                    cx + ox as f32 * blur_radius,
                                    cy + oy as f32 * blur_radius,
                                );
                                ar += r;
                                ag += g;
                                ab += b;
                                aa += a;
                            }
                        }
                        let (_, _, _, _, sx, sy) = sample_at(cx, cy);
                        (ar / 9.0, ag / 9.0, ab / 9.0, aa / 9.0, sx, sy)
                    } else {
                        sample_at(cx, cy)
                    };

                    // Wipe reveal in canvas space.
                    let mut alpha_factor = transition_factor;
                    if let Some(t) = layer.transition {
                        if t.kind == TransitionType::Wipe {
                            let inside = match t.direction {
                                TransitionDirection::Left => cx < t.progress * cw,
                                TransitionDirection::Right => cx > (1.0 - t.progress) * cw,
                                TransitionDirection::Up => cy > (1.0 - t.progress) * ch,
                                TransitionDirection::Down => cy < t.progress * ch,
                            };
                            if !inside {
                                alpha_factor *= 0.0;
                            }
                        }
                    }

                    // Grade -> LUT.
                    (sr, sg, sb) = grade_pixel(sr, sg, sb, &layer.grade);
                    if let Some(lut) = &layer.lut {
                        (sr, sg, sb) = lut_trilinear(lut, sr, sg, sb);
                    }

                    let mut src_alpha = sa * alpha_factor;

                    // Chroma key alpha + despill.
                    if let Some(chroma) = layer.chroma {
                        let dist = ((sr - chroma.key_r).powi(2)
                            + (sg - chroma.key_g).powi(2)
                            + (sb - chroma.key_b).powi(2))
                        .sqrt()
                            / 3.0f32.sqrt();
                        let edge = smoothstep(
                            chroma.similarity,
                            chroma.similarity + chroma.smoothness,
                            dist,
                        );
                        src_alpha *= edge;
                        let peak = sr.max(sb);
                        if sg > peak {
                            sg += (peak - sg) * chroma.spill;
                        }
                    }

                    // Mask alpha in canvas space.
                    if let Some(mask) = layer.mask {
                        let mcx = mask.cx * cw;
                        let mcy = mask.cy * ch;
                        let (msin, mcos) = mask.rotation_deg.to_radians().sin_cos();
                        let lx = cx - mcx;
                        let ly = cy - mcy;
                        let rx = mcos * lx + msin * ly;
                        let ry = -msin * lx + mcos * ly;
                        let hw = mask.half_w * cw;
                        let hh = mask.half_h * ch;
                        let sd = match mask.kind {
                            MaskKind::Rect => (rx.abs() - hw).max(ry.abs() - hh),
                            MaskKind::Ellipse => {
                                (((rx / hw).powi(2) + (ry / hh).powi(2)).sqrt() - 1.0) * hw.min(hh)
                            }
                        };
                        let feather_px = mask.feather * cw.min(ch);
                        let inside = 1.0 - smoothstep(-feather_px * 0.5, feather_px * 0.5, sd);
                        src_alpha *= if mask.invert { 1.0 - inside } else { inside };
                    }

                    // Corner radius in cropped-layer space.
                    if transform.corner_radius_px > 0.0 {
                        let r = transform.corner_radius_px
                            / transform
                                .scale_x
                                .abs()
                                .min(transform.scale_y.abs())
                                .max(1e-6);
                        let cxr = crop_w * 0.5;
                        let cyr = crop_h * 0.5;
                        let qx = (lsx - cxr).abs() - (cxr - r);
                        let qy = (lsy - cyr).abs() - (cyr - r);
                        let outside = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - r;
                        src_alpha *= 1.0 - smoothstep(-0.5, 0.5, outside);
                    }

                    // Drop shadow under the layer.
                    let mut dst_alpha = f32::from(out[i + 3]) / 255.0;
                    let mut dst_r = f32::from(out[i + 2]) / 255.0;
                    let mut dst_g = f32::from(out[i + 1]) / 255.0;
                    let mut dst_b = f32::from(out[i]) / 255.0;
                    if let Some(shadow) = transform.shadow {
                        let (mut acc, mut count) = (0.0f32, 0u32);
                        for oy in -1..=1 {
                            for ox in -1..=1 {
                                let bx = cx - shadow.dx + ox as f32 * shadow.blur_px;
                                let by = cy - shadow.dy + oy as f32 * shadow.blur_px;
                                acc += sample_at(bx, by).3;
                                count += 1;
                            }
                        }
                        let sh_alpha = (acc / count.max(1) as f32) * shadow.opacity * layer.opacity;
                        let o = sh_alpha + dst_alpha * (1.0 - sh_alpha);
                        if o > 0.0 {
                            dst_r =
                                (shadow.r * sh_alpha + dst_r * dst_alpha * (1.0 - sh_alpha)) / o;
                            dst_g =
                                (shadow.g * sh_alpha + dst_g * dst_alpha * (1.0 - sh_alpha)) / o;
                            dst_b =
                                (shadow.b * sh_alpha + dst_b * dst_alpha * (1.0 - sh_alpha)) / o;
                        }
                        dst_alpha = o;
                    }

                    let src_alpha = (src_alpha * layer.opacity).clamp(0.0, 1.0);
                    let out_alpha = src_alpha + dst_alpha * (1.0 - src_alpha);
                    if out_alpha > 0.0 {
                        for (channel, src_c, dst_c) in [
                            (2usize, sr, dst_r),
                            (1usize, sg, dst_g),
                            (0usize, sb, dst_b),
                        ] {
                            let blended = blend_channel(layer.blend, src_c, dst_c);
                            let composite = src_alpha * (1.0 - dst_alpha) * src_c
                                + src_alpha * dst_alpha * blended
                                + (1.0 - src_alpha) * dst_alpha * dst_c;
                            let value = composite / out_alpha;
                            out[i + channel] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                    }
                    out[i + 3] = (out_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        }
        VideoFrame::new(canvas.width, canvas.height, at, out)
    }
}

fn blend_channel(mode: BlendMode, src: f32, dst: f32) -> f32 {
    match mode {
        BlendMode::Normal => src,
        BlendMode::Multiply => src * dst,
        BlendMode::Screen => 1.0 - (1.0 - src) * (1.0 - dst),
        BlendMode::Overlay => {
            if dst <= 0.5 {
                2.0 * src * dst
            } else {
                1.0 - 2.0 * (1.0 - src) * (1.0 - dst)
            }
        }
        BlendMode::Darken => src.min(dst),
        BlendMode::Lighten => src.max(dst),
        BlendMode::Difference => (src - dst).abs(),
    }
}
