//! `vicut-gpu` — V2 compositor crate.
//!
//! Phase 2 ships two implementations of the
//! `vicut_engine_api::Compositor` contract behind the same
//! [`CompositeLayer`]s (preview == export, same shader graph):
//! - [`ReferenceCompositor`] — CPU golden model, straight-alpha
//!   per-pixel math. Headless parity tests pixel-match the wgpu path
//!   against it within ±1/255.
//! - [`WgpuCompositor`] — self-contained wgpu device (hardware
//!   adapters first, software/WARP fallback), pooled textures,
//!   ping-pong canvas passes, compute-shader scopes.
//!
//! Canonical per-layer order (identical in both implementations):
//! transform sampling (crop → flip → anchor/scale/rotate inverse-map
//! bilinear, clamp-to-edge) → transition geometry (Wipe reveal, Blur
//! taps; Slide/Push/Zoom/CrossDissolve/Fade fold into the effective
//! transform/opacity on the Rust side, shared by both paths) →
//! `grade_pixel` → 3D LUT trilinear (values quantized to 8-bit in
//! both paths) → chroma alpha + despill → mask alpha → corner-radius
//! alpha → drop shadow (9-tap box blur of the layer alpha silhouette,
//! source-over under the layer) → CSS separable blend over the
//! destination. Scopes binning is canonical in
//! `vicut_engine_api::Scopes::accumulate_bgra`.
//!
//! `device.poll(PollType::Wait)` blocks by design and is only ever
//! called from the caller's worker thread (desktop background
//! executor) — never from a GPUI `render()`.

use std::collections::HashMap;
use std::sync::Mutex;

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
fn effective_transform(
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

/// Canonical CPU scopes over a final BGRA frame.
pub fn compute_scopes(frame: &VideoFrame) -> Scopes {
    let mut scopes = Scopes::EMPTY;
    for y in 0..frame.height {
        for x in 0..frame.width {
            let i = (y as usize * frame.width as usize + x as usize) * 4;
            scopes.accumulate_bgra(&frame.bgra[i..i + 4], y, frame.height);
        }
    }
    scopes
}

fn validate_layer(layer: &CompositeLayer) -> EngineResult<()> {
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

// ---------------------------------------------------------------------------
// wgpu compositor (Phase 2)
// ---------------------------------------------------------------------------

const GRADE_WGSL: &str = r#"
fn smoothstep_e(e0: f32, e1: f32, x: f32) -> f32 {
    if (e1 <= e0) { return select(0.0, 1.0, x >= e1); }
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// grade fields by index: 0 exposure, 1 brightness, 2 contrast,
// 3 saturation, 4 temperature, 5 highlights, 6 shadows, 7 whites,
// 8 blacks, 9 vibrance, 10 tint (already clamped on the CPU side).
fn grade_px(rgb_in: vec3f, g: array<f32, 11>) -> vec3f {
    var rgb = rgb_in;
    let gain = exp2(g[0]) * g[1];
    rgb *= gain;
    let center = 128.0 / 255.0;
    rgb = (rgb - center) * g[2] + vec3f(center);
    let luma = dot(rgb, vec3f(0.299, 0.587, 0.114));
    rgb = luma + (rgb - luma) * g[3];
    let warm = g[4] * (60.0 / 255.0);
    rgb.r += warm;
    rgb.b -= warm;
    if (g[9] != 0.0) {
        let mx = max(rgb.r, max(rgb.g, rgb.b));
        let mn = min(rgb.r, min(rgb.g, rgb.b));
        var current = 0.0;
        if (mx > 1e-6) { current = (mx - mn) / mx; }
        let boost = 1.0 + g[9] * 0.5 * (1.0 - clamp(current, 0.0, 1.0));
        let l2 = dot(rgb, vec3f(0.299, 0.587, 0.114));
        rgb = l2 + (rgb - l2) * boost;
    }
    if (g[6] != 0.0) { rgb += g[6] * 0.25 * (1.0 - vec3f(smoothstep_e(0.0, 0.5, rgb.r), smoothstep_e(0.0, 0.5, rgb.g), smoothstep_e(0.0, 0.5, rgb.b))); }
    if (g[5] != 0.0) { rgb += g[5] * 0.25 * vec3f(smoothstep_e(0.5, 1.0, rgb.r), smoothstep_e(0.5, 1.0, rgb.g), smoothstep_e(0.5, 1.0, rgb.b)); }
    if (g[7] != 0.0) { rgb += g[7] * 0.15 * vec3f(smoothstep_e(0.8, 1.0, rgb.r), smoothstep_e(0.8, 1.0, rgb.g), smoothstep_e(0.8, 1.0, rgb.b)); }
    if (g[8] != 0.0) { rgb -= g[8] * 0.15 * (1.0 - vec3f(smoothstep_e(0.0, 0.2, rgb.r), smoothstep_e(0.0, 0.2, rgb.g), smoothstep_e(0.0, 0.2, rgb.b))); }
    if (g[10] != 0.0) { rgb.r += g[10] * 0.08; rgb.g -= g[10] * 0.08; }
    return clamp(rgb, vec3f(0.0), vec3f(1.0));
}

fn blend_ch(mode: u32, src: f32, dst: f32) -> f32 {
    switch mode {
        case 1u: { return src * dst; }
        case 2u: { return 1.0 - (1.0 - src) * (1.0 - dst); }
        case 3u: {
            if (dst <= 0.5) { return 2.0 * src * dst; }
            return 1.0 - 2.0 * (1.0 - src) * (1.0 - dst);
        }
        case 4u: { return min(src, dst); }
        case 5u: { return max(src, dst); }
        case 6u: { return abs(src - dst); }
        default: { return src; }
    }
}
"#;

/// Layer pass. Uniforms are `array<vec4<f32>, 20>` (WGSL uniform
/// arrays must stride 16 bytes per element; the Rust side packs the
/// 80 floats sequentially and the shader reads value `i` via
/// `uf(i)` = lane `i & 3` of element `i >> 2`). Index map:
/// 0,1 canvas wh · 2,3 src wh · 4,5 cropped wh · 6,7 pos ·
/// 8,9 scale · 10,11 anchor px · 12,13 crop origin px ·
/// 14 cos · 15 sin · 16 flip_h · 17 flip_v · 18 corner radius (layer px) ·
/// 19 shadow on · 20 shadow blur · 21 lut size (0 = none) ·
/// 22,23 shadow offset · 28,29,30,31 shadow r,g,b,opacity ·
/// 32..43 grade[11] · 43 mask kind (-1 off, 0 rect, 1 ellipse) ·
/// 44 mask invert · 45 mask feather px · 47,48 mask center px ·
/// 49,50 mask half px · 51,52 mask cos,sin · 54,55,56 chroma key rgb ·
/// 57 similarity · 58 smoothness · 59 spill · 60 chroma on ·
/// 61 transition kind (-1 off, 0 dissolve, 1 fade, 2 wipe, 3 slide,
/// 4 zoom, 5 blur) · 62 direction (0 left, 1 right, 2 up, 3 down) ·
/// 63 progress · 64 layer opacity · 65 blend mode · 66 trans factor.
const LAYER_WGSL: &str = r#"
@group(0) @binding(0) var dst_tex: texture_2d<f32>;
@group(0) @binding(1) var layer_tex: texture_2d<f32>;
@group(0) @binding(2) var lut_tex: texture_3d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> u: array<vec4<f32>, 20>;

fn uf(i: u32) -> f32 { return u[i >> 2u][i & 3u]; }

fn layer_uv(cpos: vec2f) -> vec2f {
    let d = cpos - vec2f(uf(6), uf(7));
    let lx = (uf(14) * d.x + uf(15) * d.y) / uf(8);
    let ly = (-uf(15) * d.x + uf(14) * d.y) / uf(9);
    var sx = lx + uf(10);
    var sy = ly + uf(11);
    sx = mix(sx, uf(4) - sx, uf(16));
    sy = mix(sy, uf(5) - sy, uf(17));
    return vec2f(uf(12) + sx, uf(13) + sy);
}

fn sample_layer_at(cpos: vec2f) -> vec4f {
    let sp = layer_uv(cpos);
    return textureSampleLevel(layer_tex, samp, sp / vec2f(uf(2), uf(3)), 0.0);
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(p[i], 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) fc: vec4f) -> @location(0) vec4f {
    let cpos = fc.xy;
    var src: vec4f;
    if (uf(61) > 4.5) { // Blur transition
        let radius = uf(63) * 12.0;
        var acc = vec4f(0.0);
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            for (var ox = -1; ox <= 1; ox = ox + 1) {
                acc += sample_layer_at(cpos + vec2f(f32(ox) * radius, f32(oy) * radius));
            }
        }
        src = acc / 9.0;
    } else {
        src = sample_layer_at(cpos);
    }
    var grade = array<f32, 11>();
    for (var i = 0u; i < 11u; i = i + 1u) { grade[i] = uf(32u + i); }
    var rgb = grade_px(src.rgb, grade);
    if (uf(21) > 0.5) {
        let sz = uf(21);
        let uvw = rgb * ((sz - 1.0) / sz) + 0.5 / sz;
        rgb = textureSampleLevel(lut_tex, samp, uvw, 0.0).rgb;
    }
    var src_alpha = src.a * uf(66);
    // Wipe reveal (kind 2).
    if (uf(61) > 1.5 && uf(61) < 2.5) {
        let p = uf(63);
        var inside = true;
        switch u32(uf(62) + 0.5) {
            case 0u: { inside = cpos.x < p * uf(0); }
            case 1u: { inside = cpos.x > (1.0 - p) * uf(0); }
            case 2u: { inside = cpos.y > (1.0 - p) * uf(1); }
            default: { inside = cpos.y < p * uf(1); }
        }
        if (!inside) { src_alpha = 0.0; }
    }
    // Chroma key + despill.
    if (uf(60) > 0.5) {
        let key = vec3f(uf(54), uf(55), uf(56));
        let dist = length(rgb - key) / 1.7320508;
        src_alpha *= smoothstep_e(uf(57), uf(57) + uf(58), dist);
        let peak = max(rgb.r, rgb.b);
        if (rgb.g > peak) { rgb.g += (peak - rgb.g) * uf(59); }
    }
    // Mask.
    if (uf(43) >= -0.5) {
        let center = vec2f(uf(47), uf(48));
        let half = vec2f(uf(49), uf(50));
        let d = cpos - center;
        let rx = uf(51) * d.x + uf(52) * d.y;
        let ry = -uf(52) * d.x + uf(51) * d.y;
        var sd: f32;
        if (uf(43) < 0.5) {
            sd = max(abs(rx) - half.x, abs(ry) - half.y);
        } else {
            sd = (length(vec2f(rx / half.x, ry / half.y)) - 1.0) * min(half.x, half.y);
        }
        let feather = uf(45);
        let inside = 1.0 - smoothstep_e(-feather * 0.5, feather * 0.5, sd);
        src_alpha *= select(inside, 1.0 - inside, uf(44) > 0.5);
    }
    // Corner radius in cropped-layer space.
    if (uf(18) > 0.0) {
        let sp = layer_uv(cpos);
        let lc = sp - vec2f(uf(12), uf(13)); // cropped coords (pre-flip equivalent: radius is symmetric)
        // Note: layer_uv already applied crop offset; flip is symmetric for a rounded rect.
        let half = vec2f(uf(4), uf(5)) * 0.5;
        let r = uf(18);
        let q = abs(lc - half) - (half - vec2f(r));
        let sd = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
        src_alpha *= 1.0 - smoothstep_e(-0.5, 0.5, sd);
    }
    // Destination + shadow under the layer.
    let dst4 = textureSampleLevel(dst_tex, samp, cpos / vec2f(uf(0), uf(1)), 0.0);
    var dst_rgb = dst4.rgb;
    var dst_alpha = dst4.a;
    if (uf(19) > 0.5) {
        var acc = 0.0;
        let soff = vec2f(uf(22), uf(23));
        for (var oy = -1; oy <= 1; oy = oy + 1) {
            for (var ox = -1; ox <= 1; ox = ox + 1) {
                let bp = cpos - soff + vec2f(f32(ox) * uf(20), f32(oy) * uf(20));
                acc += sample_layer_at(bp).a;
            }
        }
        let sh_a = (acc / 9.0) * uf(31) * uf(64);
        let oa = sh_a + dst_alpha * (1.0 - sh_a);
        if (oa > 0.0) {
            dst_rgb = (vec3f(uf(28), uf(29), uf(30)) * sh_a + dst_rgb * dst_alpha * (1.0 - sh_a)) / oa;
        }
        dst_alpha = oa;
    }
    let sa = clamp(src_alpha * uf(64), 0.0, 1.0);
    let oa = sa + dst_alpha * (1.0 - sa);
    if (oa <= 0.0) { return vec4f(0.0); }
    let mode = u32(uf(65) + 0.5);
    var co = vec3f(0.0);
    for (var c = 0u; c < 3u; c = c + 1u) {
        let s = rgb[c];
        let d = dst_rgb[c];
        let bl = blend_ch(mode, s, d);
        co[c] = (sa * (1.0 - dst_alpha) * s + sa * dst_alpha * bl + (1.0 - sa) * dst_alpha * d) / oa;
    }
    return vec4f(clamp(co, vec3f(0.0), vec3f(1.0)), clamp(oa, 0.0, 1.0));
}
"#;

const ADJUST_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: array<vec4<f32>, 4>;

fn uf(i: u32) -> f32 { return u[i >> 2u][i & 3u]; }
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
    return vec4f(p[i], 0.0, 1.0);
}
@fragment fn fs(@builtin(position) fc: vec4f) -> @location(0) vec4f {
    let dims = vec2f(f32(textureDimensions(src_tex).x), f32(textureDimensions(src_tex).y));
    let px = textureSampleLevel(src_tex, samp, fc.xy / dims, 0.0);
    var grade = array<f32, 11>();
    for (var i = 0u; i < 11u; i = i + 1u) { grade[i] = uf(i); }
    return vec4f(grade_px(px.rgb, grade), px.a);
}
"#;

const SCOPES_WGSL: &str = r#"
@group(0) @binding(0) var src_tex: texture_storage_2d<rgba8unorm, read>;
@group(0) @binding(1) var<storage, read_write> bins: array<atomic<u32>>;
@group(0) @binding(2) var<uniform> u: vec4<u32>;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    if (gid.x >= u.x || gid.y >= u.y) { return; }
    let px = textureLoad(src_tex, vec2i(gid.xy));
    let rb = u32(round(px.r * 255.0));
    let gb = u32(round(px.g * 255.0));
    let bb = u32(round(px.b * 255.0));
    atomicAdd(&bins[rb], 1u);
    atomicAdd(&bins[256u + gb], 1u);
    atomicAdd(&bins[512u + bb], 1u);
    let luma = clamp(i32(round(0.299 * f32(rb) + 0.587 * f32(gb) + 0.114 * f32(bb))), 0, 255);
    let lu = u32(luma);
    atomicAdd(&bins[768u + lu], 1u);
    let col = min(lu * 64u / 256u, 63u);
    var row_bin = 0u;
    if (u.y > 0u) { row_bin = min(gid.y * 64u / u.y, 63u); }
    atomicAdd(&bins[1024u + col * 64u + row_bin], 1u);
    let lf = f32(lu) / 255.0;
    let ub = u32(clamp(round(((f32(bb) / 255.0 - lf) * 0.5 + 0.5) * 63.0), 0.0, 63.0));
    let vb = u32(clamp(round(((f32(rb) / 255.0 - lf) * 0.5 + 0.5) * 63.0), 0.0, 63.0));
    atomicAdd(&bins[5120u + ub * 64u + vb], 1u);
}
"#;

fn blend_mode_id(mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => 0.0,
        BlendMode::Multiply => 1.0,
        BlendMode::Screen => 2.0,
        BlendMode::Overlay => 3.0,
        BlendMode::Darken => 4.0,
        BlendMode::Lighten => 5.0,
        BlendMode::Difference => 6.0,
    }
}

fn transition_ids(layer: &CompositeLayer) -> (f32, f32, f32) {
    match layer.transition {
        None => (-1.0, 0.0, 0.0),
        Some(t) => {
            let kind = match t.kind {
                TransitionType::CrossDissolve => 0.0,
                TransitionType::Fade => 1.0,
                TransitionType::Wipe => 2.0,
                TransitionType::Slide => 3.0,
                TransitionType::Zoom => 4.0,
                TransitionType::Blur => 5.0,
            };
            let dir = match t.direction {
                TransitionDirection::Left => 0.0,
                TransitionDirection::Right => 1.0,
                TransitionDirection::Up => 2.0,
                TransitionDirection::Down => 3.0,
            };
            (kind, dir, t.progress)
        }
    }
}

fn grade_floats(grade: &vicut_core::ColorGrade) -> [f32; 11] {
    let g = grade.clamped();
    [
        g.exposure,
        g.brightness,
        g.contrast,
        g.saturation,
        g.temperature,
        g.highlights,
        g.shadows,
        g.whites,
        g.blacks,
        g.vibrance,
        g.tint,
    ]
}

/// Pack uniform floats sequentially (4 bytes each). The WGSL side
/// declares `array<vec4<f32>, N>` (128-bit stride is mandatory in
/// uniform address space) and reads value `i` as lane `i & 3` of
/// element `i >> 2`, so packed order matches exactly.
fn uniform_bytes(values: &[f32]) -> Vec<u8> {
    let mut bytes = vec![0u8; values.len() * 4];
    for (i, v) in values.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn block_on_with_poll<F: std::future::Future>(poll: &dyn Fn(), fut: F) -> Option<F::Output> {
    use std::task::{Context, Poll};
    use std::time::{Duration, Instant};
    let waker = std::task::Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut fut = Box::pin(fut);
    // Bounded wait: a wedged adapter/device request surfaces as a
    // typed timeout at the call site instead of spinning forever.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return Some(v),
            Poll::Pending => {
                poll();
                if Instant::now() >= deadline {
                    return None;
                }
                std::thread::yield_now();
            }
        }
    }
}

struct GpuState {
    canvas_a: Option<wgpu::Texture>,
    canvas_b: Option<wgpu::Texture>,
    canvas_size: (u32, u32),
    pool_tex: HashMap<(u32, u32), Vec<wgpu::Texture>>,
    lut_cache: Option<(Lut3d, wgpu::Texture)>,
    uniform: wgpu::Buffer,
}

impl GpuState {
    fn canvas_pair(
        &mut self,
        device: &wgpu::Device,
        canvas: CanvasSize,
    ) -> (wgpu::Texture, wgpu::Texture) {
        let key = (canvas.width, canvas.height);
        if self.canvas_size != key || self.canvas_a.is_none() || self.canvas_b.is_none() {
            let make = |label: &str| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: canvas.width,
                        height: canvas.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            };
            self.canvas_a = Some(make("vicut-canvas-a"));
            self.canvas_b = Some(make("vicut-canvas-b"));
            self.canvas_size = key;
        }
        (
            self.canvas_a.clone().expect("canvas a"),
            self.canvas_b.clone().expect("canvas b"),
        )
    }

    fn take_layer_texture(&mut self, device: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
        if let Some(free) = self.pool_tex.get_mut(&(w, h)) {
            if let Some(tex) = free.pop() {
                return tex;
            }
        }
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-layer"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    fn return_layer_texture(&mut self, tex: wgpu::Texture) {
        let size = tex.size();
        let entry = self.pool_tex.entry((size.width, size.height)).or_default();
        // Bounded free list: at most 4 retained per size.
        if entry.len() < 4 {
            entry.push(tex);
        }
    }

    fn pooled_count(&self) -> usize {
        self.pool_tex.values().map(Vec::len).sum::<usize>()
            + usize::from(self.canvas_a.is_some())
            + usize::from(self.canvas_b.is_some())
    }
}

/// Self-contained wgpu compositor (offscreen textures + readback;
/// GPUI surface sharing is a later phase). All `&self` methods are
/// safe to call from a single worker thread; pool state lives
/// behind a mutex so the `Compositor` trait (`&self`) holds.
pub struct WgpuCompositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    backend_label: String,
    layer_pipeline: wgpu::RenderPipeline,
    adjust_pipeline: wgpu::RenderPipeline,
    scopes_pipeline: wgpu::ComputePipeline,
    sampler: wgpu::Sampler,
    dummy_lut: wgpu::Texture,
    state: Mutex<GpuState>,
}

impl WgpuCompositor {
    /// Create a device: hardware adapters first; wgpu-hal falls
    /// back to software (WARP/llvmpipe) automatically when no
    /// hardware adapter exists — headless CI therefore executes
    /// the real WGSL. Typed `BackendFailure` when no adapter
    /// exists at all; callers fall back to [`ReferenceCompositor`]
    /// labelled. Blocks only via instance/device polling on the
    /// calling (worker) thread.
    pub fn new() -> EngineResult<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = block_on_with_poll(
            &|| {},
            instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            }),
        )
        .ok_or_else(|| EngineError::BackendFailure("wgpu adapter request timed out".into()))?
        .map_err(|e| EngineError::BackendFailure(format!("no wgpu adapter available: {e}")))?;
        let info = adapter.get_info();
        let backend_label = format!("{} ({:?})", info.name, info.backend);
        let (device, queue) = block_on_with_poll(
            &|| {},
            adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("vicut-gpu"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                memory_hints: Default::default(),
                trace: Default::default(),
            }),
        )
        .ok_or_else(|| EngineError::BackendFailure("wgpu device request timed out".into()))?
        .map_err(|e| EngineError::BackendFailure(format!("wgpu device request failed: {e}")))?;

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vicut-linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let target = [Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let make_pipeline = |label: &str, source: String| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    targets: &target,
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let layer_pipeline = make_pipeline("vicut-layer", format!("{GRADE_WGSL}\n{LAYER_WGSL}"));
        let adjust_pipeline = make_pipeline("vicut-adjust", format!("{GRADE_WGSL}\n{ADJUST_WGSL}"));

        let scopes_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vicut-scopes"),
            source: wgpu::ShaderSource::Wgsl(SCOPES_WGSL.into()),
        });
        let scopes_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("vicut-scopes-pipeline"),
            layout: None,
            module: &scopes_module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });

        // Dummy 2x2x2 LUT bound when a layer has none.
        let dummy_lut = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-lut-dummy"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut dummy_data = Vec::with_capacity(2 * 2 * 2 * 4);
        for b in 0..2u8 {
            for g in 0..2u8 {
                for r in 0..2u8 {
                    dummy_data.extend_from_slice(&[r * 255, g * 255, b * 255, 255]);
                }
            }
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &dummy_lut,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            &dummy_data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: Some(2),
            },
            wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 2,
            },
        );

        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-uniforms"),
            size: 80 * 4,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Ok(Self {
            device,
            queue,
            backend_label,
            layer_pipeline,
            adjust_pipeline,
            scopes_pipeline,
            sampler,
            dummy_lut,
            state: Mutex::new(GpuState {
                canvas_a: None,
                canvas_b: None,
                canvas_size: (0, 0),
                pool_tex: HashMap::new(),
                lut_cache: None,
                uniform,
            }),
        })
    }

    /// Human-readable adapter label for Settings/status surfaces.
    pub fn backend_label(&self) -> &str {
        &self.backend_label
    }

    /// Retained pooled textures (layer free lists + canvas pair).
    /// The soak test asserts this stays bounded across composites.
    pub fn pooled_texture_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pooled_count()
    }

    fn lut_texture(&self, lut: &Lut3d, state: &mut GpuState) -> wgpu::Texture {
        if let Some((cached, tex)) = &state.lut_cache {
            if cached == lut {
                return tex.clone();
            }
        }
        let size = lut.size;
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-lut"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: size,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mut bytes = Vec::with_capacity(lut.data.len() / 3 * 4);
        for i in (0..lut.data.len()).step_by(3) {
            bytes.push((lut.data[i].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push((lut.data[i + 1].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push((lut.data[i + 2].clamp(0.0, 1.0) * 255.0).round() as u8);
            bytes.push(255);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 4),
                rows_per_image: Some(size),
            },
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: size,
            },
        );
        state.lut_cache = Some((lut.clone(), tex.clone()));
        tex
    }

    fn upload_layer(&self, tex: &wgpu::Texture, frame: &VideoFrame) {
        let row_bytes = frame.width as usize * 4;
        let padded = row_bytes.div_ceil(256) * 256;
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(padded as u32),
            rows_per_image: Some(frame.height),
        };
        let extent = wgpu::Extent3d {
            width: frame.width,
            height: frame.height,
            depth_or_array_layers: 1,
        };
        let mut staging = vec![0u8; padded * frame.height as usize];
        for y in 0..frame.height as usize {
            staging[y * padded..y * padded + row_bytes]
                .copy_from_slice(&frame.bgra[y * row_bytes..(y + 1) * row_bytes]);
        }
        // BGRA (engine) -> RGBA (Rgba8Unorm texture) swizzle. Row-tail
        // padding bytes are zero; swapping equal zeros is a no-op.
        for px in staging.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            &staging,
            layout,
            extent,
        );
    }

    fn readback(&self, src: &wgpu::Texture, canvas: CanvasSize) -> EngineResult<Vec<u8>> {
        let row_bytes = canvas.width as usize * 4;
        let padded = row_bytes.div_ceil(256) * 256;
        let total = padded
            .checked_mul(canvas.height as usize)
            .ok_or(EngineError::InvalidArgument("canvas byte length overflow"))?;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-readback"),
            size: total as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: src,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(canvas.height),
                },
            },
            wgpu::Extent3d {
                width: canvas.width,
                height: canvas.height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        // Blocks this (worker) thread until the GPU answers — the
        // desktop calls composite only from its background executor.
        let _ = self.device.poll(wgpu::PollType::Wait);
        rx.recv()
            .map_err(|_| EngineError::BackendFailure("wgpu readback channel closed".into()))?
            .map_err(|e| EngineError::BackendFailure(format!("wgpu readback map failed: {e:?}")))?;
        let view = buffer.get_mapped_range(..);
        let mut out = vec![0u8; row_bytes * canvas.height as usize];
        for y in 0..canvas.height as usize {
            out[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&view[y * padded..y * padded + row_bytes]);
        }
        drop(view);
        buffer.unmap();
        // RGBA (texture) -> BGRA (engine) swizzle, inverse of upload.
        for px in out.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Ok(out)
    }

    fn run_layers(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        adjustment: Option<&vicut_core::ColorGrade>,
    ) -> EngineResult<wgpu::Texture> {
        canvas.validate()?;
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let (tex_a, tex_b) = state.canvas_pair(&self.device, canvas);

        // Start from a transparent canvas A.
        {
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            let view = tex_a.create_view(&wgpu::TextureViewDescriptor::default());
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vicut-clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            drop(_pass);
            self.queue.submit(Some(encoder.finish()));
        }

        let mut dst_is_a = true;
        let cw = canvas.width as f32;
        let ch = canvas.height as f32;

        for layer in layers {
            validate_layer(layer)?;

            let (transform, factor) = effective_transform(layer, canvas);
            let src_w = layer.frame.width as f32;
            let src_h = layer.frame.height as f32;
            let crop_w = src_w * (1.0 - transform.crop_left - transform.crop_right);
            let crop_h = src_h * (1.0 - transform.crop_top - transform.crop_bottom);
            let (sin, cos) = transform.rotation_deg.to_radians().sin_cos();
            let (t_kind, t_dir, progress) = transition_ids(layer);
            let corner_layer = if transform.corner_radius_px > 0.0 {
                transform.corner_radius_px
                    / transform
                        .scale_x
                        .abs()
                        .min(transform.scale_y.abs())
                        .max(1e-6)
            } else {
                0.0
            };
            let (shadow, shadow_on) = match transform.shadow {
                Some(s) => (s, 1.0f32),
                None => (
                    vicut_engine_api::DropShadow {
                        dx: 0.0,
                        dy: 0.0,
                        blur_px: 0.0,
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                        opacity: 0.0,
                    },
                    0.0,
                ),
            };
            let (
                mask_kind,
                mask_cx,
                mask_cy,
                mask_hw,
                mask_hh,
                mask_feather_px,
                mask_invert,
                msin,
                mcos,
            ) = match layer.mask {
                Some(m) => {
                    let (s, c) = m.rotation_deg.to_radians().sin_cos();
                    let kind = match m.kind {
                        MaskKind::Rect => 0.0,
                        MaskKind::Ellipse => 1.0,
                    };
                    (
                        kind,
                        m.cx * cw,
                        m.cy * ch,
                        m.half_w * cw,
                        m.half_h * ch,
                        m.feather * cw.min(ch),
                        if m.invert { 1.0 } else { 0.0 },
                        s,
                        c,
                    )
                }
                None => (0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0),
            };
            let chroma_on = if layer.chroma.is_some() { 1.0 } else { 0.0 };
            let (key_r, key_g, key_b, similarity, smoothness, spill) = match layer.chroma {
                Some(c) => (
                    c.key_r,
                    c.key_g,
                    c.key_b,
                    c.similarity,
                    c.smoothness,
                    c.spill,
                ),
                None => (0.0, 0.0, 0.0, 0.0, 1.0, 0.0),
            };

            let mut u = [0.0f32; 80];
            u[0] = cw;
            u[1] = ch;
            u[2] = src_w;
            u[3] = src_h;
            u[4] = crop_w;
            u[5] = crop_h;
            u[6] = transform.pos_x;
            u[7] = transform.pos_y;
            u[8] = transform.scale_x;
            u[9] = transform.scale_y;
            u[10] = transform.anchor_x * crop_w;
            u[11] = transform.anchor_y * crop_h;
            u[12] = transform.crop_left * src_w;
            u[13] = transform.crop_top * src_h;
            u[14] = cos;
            u[15] = sin;
            u[16] = if transform.flip_h { 1.0 } else { 0.0 };
            u[17] = if transform.flip_v { 1.0 } else { 0.0 };
            u[18] = corner_layer;
            u[19] = shadow_on;
            u[20] = shadow.blur_px;
            u[21] = layer.lut.as_ref().map(|l| l.size as f32).unwrap_or(0.0);
            u[22] = shadow.dx;
            u[23] = shadow.dy;
            u[28] = shadow.r;
            u[29] = shadow.g;
            u[30] = shadow.b;
            u[31] = shadow.opacity;
            u[32..43].copy_from_slice(&grade_floats(&layer.grade));
            u[43] = if layer.mask.is_some() {
                mask_kind
            } else {
                -1.0
            };
            u[44] = mask_invert;
            u[45] = mask_feather_px;
            u[47] = mask_cx;
            u[48] = mask_cy;
            u[49] = mask_hw;
            u[50] = mask_hh;
            u[51] = mcos;
            u[52] = msin;
            u[54] = key_r;
            u[55] = key_g;
            u[56] = key_b;
            u[57] = similarity;
            u[58] = smoothness;
            u[59] = spill;
            u[60] = chroma_on;
            u[61] = t_kind;
            u[62] = t_dir;
            u[63] = progress;
            u[64] = layer.opacity;
            u[65] = blend_mode_id(layer.blend);
            u[66] = factor;
            self.queue
                .write_buffer(&state.uniform, 0, &uniform_bytes(&u));

            let layer_tex =
                state.take_layer_texture(&self.device, layer.frame.width, layer.frame.height);
            self.upload_layer(&layer_tex, &layer.frame);
            let lut_tex = match &layer.lut {
                Some(lut) => self.lut_texture(lut, &mut state),
                None => self.dummy_lut.clone(),
            };
            let (dst_tex, out_tex) = if dst_is_a {
                (tex_a.clone(), tex_b.clone())
            } else {
                (tex_b.clone(), tex_a.clone())
            };
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("vicut-layer-bg"),
                layout: &self.layer_pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &dst_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(
                            &layer_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&lut_tex.create_view(
                            &wgpu::TextureViewDescriptor {
                                dimension: Some(wgpu::TextureViewDimension::D3),
                                ..Default::default()
                            },
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &state.uniform,
                            offset: 0,
                            size: None,
                        }),
                    },
                ],
            });
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let out_view = out_tex.create_view(&wgpu::TextureViewDescriptor::default());
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("vicut-layer-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &out_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.layer_pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            self.queue.submit(Some(encoder.finish()));
            state.return_layer_texture(layer_tex);
            dst_is_a = !dst_is_a;
        }

        let mut current = if dst_is_a {
            tex_a.clone()
        } else {
            tex_b.clone()
        };

        if let Some(grade) = adjustment {
            if !grade.is_identity() {
                let other = if dst_is_a {
                    tex_b.clone()
                } else {
                    tex_a.clone()
                };
                let mut u = [0.0f32; 16];
                u[..11].copy_from_slice(&grade_floats(grade));
                self.queue
                    .write_buffer(&state.uniform, 0, &uniform_bytes(&u));
                let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("vicut-adjust-bg"),
                    layout: &self.adjust_pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(
                                &current.create_view(&wgpu::TextureViewDescriptor::default()),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &state.uniform,
                                offset: 0,
                                size: None,
                            }),
                        },
                    ],
                });
                let mut encoder = self
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                {
                    let out_view = other.create_view(&wgpu::TextureViewDescriptor::default());
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("vicut-adjust-pass"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &out_view,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            },
                            depth_slice: None,
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                    });
                    pass.set_pipeline(&self.adjust_pipeline);
                    pass.set_bind_group(0, &bind_group, &[]);
                    pass.draw(0..3, 0..1);
                }
                self.queue.submit(Some(encoder.finish()));
                current = other;
            }
        }
        Ok(current)
    }

    fn compute_scopes_gpu(&self, src: &wgpu::Texture, canvas: CanvasSize) -> EngineResult<Scopes> {
        const BINS_U32: u64 = 9216;
        let bins = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-scopes-bins"),
            size: BINS_U32 * 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&bins, 0, &vec![0u8; (BINS_U32 * 4) as usize]);
        let storage_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("vicut-scopes-src"),
            size: wgpu::Extent3d {
                width: canvas.width,
                height: canvas.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let uniform = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-scopes-uniforms"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut u_bytes = Vec::with_capacity(16);
        u_bytes.extend_from_slice(&canvas.width.to_le_bytes());
        u_bytes.extend_from_slice(&canvas.height.to_le_bytes());
        u_bytes.extend_from_slice(&0u32.to_le_bytes());
        u_bytes.extend_from_slice(&0u32.to_le_bytes());
        self.queue.write_buffer(&uniform, 0, &u_bytes);

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: src,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &storage_tex,
                mip_level: 0,
                aspect: wgpu::TextureAspect::All,
                origin: wgpu::Origin3d::ZERO,
            },
            wgpu::Extent3d {
                width: canvas.width,
                height: canvas.height,
                depth_or_array_layers: 1,
            },
        );
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vicut-scopes-bg"),
            layout: &self.scopes_pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &storage_tex.create_view(&wgpu::TextureViewDescriptor::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &bins,
                        offset: 0,
                        size: None,
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &uniform,
                        offset: 0,
                        size: None,
                    }),
                },
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("vicut-scopes-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.scopes_pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(canvas.width.div_ceil(16), canvas.height.div_ceil(16), 1);
        }
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vicut-scopes-readback"),
            size: BINS_U32 * 4,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&bins, 0, &staging, 0, BINS_U32 * 4);
        self.queue.submit(Some(encoder.finish()));
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), wgpu::BufferAsyncError>>();
        staging.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        let _ = self.device.poll(wgpu::PollType::Wait);
        rx.recv()
            .map_err(|_| EngineError::BackendFailure("wgpu scopes readback channel closed".into()))?
            .map_err(|e| EngineError::BackendFailure(format!("wgpu scopes map failed: {e:?}")))?;
        let view = staging.get_mapped_range(..);
        let mut scopes = Scopes::EMPTY;
        let word = |i: usize| -> u32 {
            u32::from_le_bytes([
                view[i * 4],
                view[i * 4 + 1],
                view[i * 4 + 2],
                view[i * 4 + 3],
            ])
        };
        for ch in 0..3 {
            for b in 0..256 {
                scopes.rgb_hist[ch][b] = word(ch * 256 + b);
            }
        }
        for b in 0..256 {
            scopes.luma_hist[b] = word(768 + b);
        }
        for col in 0..64 {
            for row in 0..64 {
                scopes.waveform[col][row] = word(1024 + col * 64 + row);
                scopes.vectorscope[col][row] = word(5120 + col * 64 + row);
            }
        }
        drop(view);
        staging.unmap();
        Ok(scopes)
    }

    /// Composite plus GPU-computed scopes (scopes-enabled path).
    pub fn composite_with_scopes(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: &vicut_core::ColorGrade,
    ) -> EngineResult<(VideoFrame, Scopes)> {
        let final_tex = self.run_layers(layers, canvas, Some(adjustment))?;
        let scopes = self.compute_scopes_gpu(&final_tex, canvas)?;
        let bytes = self.readback(&final_tex, canvas)?;
        Ok((
            VideoFrame::new(canvas.width, canvas.height, at, bytes)?,
            scopes,
        ))
    }

    fn composite_inner(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: Option<&vicut_core::ColorGrade>,
    ) -> EngineResult<VideoFrame> {
        let final_tex = self.run_layers(layers, canvas, adjustment)?;
        let bytes = self.readback(&final_tex, canvas)?;
        VideoFrame::new(canvas.width, canvas.height, at, bytes)
    }
}

impl Compositor for WgpuCompositor {
    fn composite(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
    ) -> EngineResult<VideoFrame> {
        self.composite_inner(layers, canvas, at, None)
    }

    fn composite_with_adjustment(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
        adjustment: &vicut_core::ColorGrade,
    ) -> EngineResult<VideoFrame> {
        self.composite_inner(layers, canvas, at, Some(adjustment))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use vicut_engine_api::{ChromaKeyParams, LayerTransform, LayerTransition, MaskParams};

    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> VideoFrame {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            px.extend_from_slice(&bgra);
        }
        VideoFrame::new(w, h, MediaTime::ZERO, px).unwrap()
    }

    fn cpu(layers: &[CompositeLayer], w: u32, h: u32) -> VideoFrame {
        ReferenceCompositor
            .composite(layers, CanvasSize::new(w, h).unwrap(), MediaTime::ZERO)
            .unwrap()
    }

    fn gpu(layers: &[CompositeLayer], w: u32, h: u32) -> Option<VideoFrame> {
        // Returns None only when no adapter exists; assert_parity
        // panics on None so the CI parity gate can never pass
        // vacuously.
        let comp = match WgpuCompositor::new() {
            Ok(c) => c,
            Err(e) => {
                eprintln!("skipping wgpu parity (no adapter): {e}");
                return None;
            }
        };
        Some(
            comp.composite_inner(
                layers,
                CanvasSize::new(w, h).unwrap(),
                MediaTime::ZERO,
                None,
            )
            .unwrap(),
        )
    }

    fn assert_parity(layers: &[CompositeLayer], w: u32, h: u32) {
        let expected = cpu(layers, w, h);
        // Loud failure: CI provides a software adapter (WARP), so a
        // missing adapter here means the parity gate did not run —
        // never a vacuous pass.
        let actual = gpu(layers, w, h)
            .expect("wgpu adapter unavailable in test environment (CI software adapter expected)");
        for (i, (a, e)) in actual.bgra.iter().zip(expected.bgra.iter()).enumerate() {
            assert!(
                (*a as i32 - *e as i32).abs() <= 1,
                "byte {i}: gpu {a} ref {e}"
            );
        }
    }

    fn layer(frame: VideoFrame, blend: BlendMode, opacity: f32) -> CompositeLayer {
        CompositeLayer::new(frame, blend, opacity).unwrap()
    }

    #[test]
    fn reference_blends_still_exact() {
        // Phase 0 golden cases must survive the full-math rewrite
        // (identity transform sampling is exact at texel centers).
        let out = cpu(
            &[
                layer(solid(1, 1, [255, 0, 0, 255]), BlendMode::Normal, 1.0),
                layer(solid(1, 1, [0, 0, 255, 255]), BlendMode::Normal, 0.5),
            ],
            1,
            1,
        );
        assert_eq!(out.bgra, vec![128, 0, 128, 255]);
        let out = cpu(
            &[
                layer(solid(1, 1, [51, 0, 0, 128]), BlendMode::Normal, 1.0),
                layer(solid(1, 1, [255, 0, 0, 128]), BlendMode::Multiply, 1.0),
            ],
            1,
            1,
        );
        assert_eq!(out.bgra, vec![119, 0, 0, 192]);
    }

    #[test]
    fn parity_blend_modes() {
        for mode in [
            BlendMode::Normal,
            BlendMode::Multiply,
            BlendMode::Screen,
            BlendMode::Overlay,
            BlendMode::Darken,
            BlendMode::Lighten,
            BlendMode::Difference,
        ] {
            let layers = vec![
                layer(solid(8, 8, [200, 120, 40, 255]), BlendMode::Normal, 1.0),
                layer(solid(8, 8, [90, 60, 220, 200]), mode, 0.9),
            ];
            assert_parity(&layers, 8, 8);
        }
    }

    #[test]
    fn parity_transform_and_grade() {
        let mut t = LayerTransform::default();
        t.pos_x = 2.0;
        t.pos_y = 1.0;
        t.scale_x = 1.5;
        t.scale_y = 0.75;
        t.rotation_deg = 15.0;
        t.crop_left = 0.1;
        t.crop_top = 0.1;
        let grade = vicut_core::ColorGrade {
            exposure: 0.4,
            saturation: 1.3,
            highlights: 0.3,
            shadows: -0.2,
            vibrance: 0.4,
            tint: -0.3,
            ..Default::default()
        };
        let layers = vec![
            layer(solid(16, 16, [30, 80, 200, 255]), BlendMode::Normal, 1.0),
            layer(solid(10, 10, [180, 60, 90, 255]), BlendMode::Normal, 1.0)
                .with_transform(t)
                .unwrap()
                .with_grade(grade)
                .unwrap(),
        ];
        assert_parity(&layers, 16, 16);
    }

    #[test]
    fn parity_mask_chroma_lut() {
        let mut lut_data = Vec::new();
        for b in 0..8u32 {
            for g in 0..8u32 {
                for r in 0..8u32 {
                    lut_data.push(r as f32 / 7.0);
                    lut_data.push(g as f32 / 7.0);
                    lut_data.push(b as f32 / 7.0);
                }
            }
        }
        let lut = Arc::new(Lut3d {
            size: 8,
            data: lut_data,
        });
        let exposure = vicut_core::ColorGrade {
            exposure: 0.3,
            ..Default::default()
        };
        let layers = vec![
            layer(solid(16, 16, [10, 10, 10, 255]), BlendMode::Normal, 1.0),
            layer(solid(16, 16, [40, 220, 60, 255]), BlendMode::Normal, 1.0)
                .with_grade(exposure)
                .unwrap()
                .with_lut(lut)
                .unwrap()
                .with_mask(MaskParams {
                    kind: MaskKind::Ellipse,
                    cx: 0.5,
                    cy: 0.5,
                    half_w: 0.3,
                    half_h: 0.3,
                    rotation_deg: 20.0,
                    feather: 0.1,
                    invert: false,
                })
                .unwrap()
                .with_chroma(ChromaKeyParams {
                    key_r: 0.15,
                    key_g: 0.85,
                    key_b: 0.2,
                    similarity: 0.25,
                    smoothness: 0.2,
                    spill: 0.5,
                })
                .unwrap(),
        ];
        assert_parity(&layers, 16, 16);
    }

    #[test]
    fn parity_transitions() {
        for (kind, direction) in [
            (TransitionType::Wipe, TransitionDirection::Left),
            (TransitionType::Wipe, TransitionDirection::Down),
            (TransitionType::Slide, TransitionDirection::Right),
            (TransitionType::Zoom, TransitionDirection::Left),
            (TransitionType::Blur, TransitionDirection::Left),
            (TransitionType::CrossDissolve, TransitionDirection::Left),
            (TransitionType::Fade, TransitionDirection::Left),
        ] {
            let layers = vec![
                layer(solid(16, 16, [200, 30, 30, 255]), BlendMode::Normal, 1.0),
                layer(solid(16, 16, [30, 30, 220, 255]), BlendMode::Normal, 1.0)
                    .with_transition(LayerTransition {
                        kind,
                        direction,
                        progress: 0.4,
                    })
                    .unwrap(),
            ];
            assert_parity(&layers, 16, 16);
        }
    }

    #[test]
    fn reference_transform_places_layer() {
        // 2x1 [red, blue] layer at pos (1,0) on a 4x1 canvas:
        // interior texels land at x=1 (red) and x=2 (blue).
        let mut t = LayerTransform::default();
        t.pos_x = 1.0;
        let frame =
            VideoFrame::new(2, 1, MediaTime::ZERO, vec![0, 0, 255, 255, 255, 0, 0, 255]).unwrap();
        let layers = vec![
            layer(frame, BlendMode::Normal, 1.0)
                .with_transform(t)
                .unwrap(),
        ];
        let out = cpu(&layers, 4, 1);
        assert_eq!(&out.bgra[4..8], [0, 0, 255, 255], "red at x=1");
        assert_eq!(&out.bgra[8..12], [255, 0, 0, 255], "blue at x=2");
    }

    #[test]
    fn reference_scopes_match_bins() {
        let frame = solid(4, 4, [0, 0, 255, 255]);
        let scopes = compute_scopes(&frame);
        assert_eq!(scopes.rgb_hist[0][255], 16);
        assert_eq!(scopes.luma_hist[76], 16);
        let total: u32 = scopes.waveform.iter().flatten().sum();
        assert_eq!(total, 16);
    }

    /// Every assembled shader must pass naga parse + validation —
    /// the same check wgpu runs inside `create_shader_module`.
    /// `cargo check` cannot see WGSL errors (Phase 2 CI caught a
    /// uniform-stride violation here), and this test needs no GPU.
    #[test]
    fn wgsl_shaders_pass_naga_validation() {
        for (label, source) in [
            ("vicut-layer", format!("{GRADE_WGSL}\n{LAYER_WGSL}")),
            ("vicut-adjust", format!("{GRADE_WGSL}\n{ADJUST_WGSL}")),
            ("vicut-scopes", SCOPES_WGSL.to_string()),
        ] {
            let module = naga::front::wgsl::parse_str(&source)
                .unwrap_or_else(|err| panic!("{label} WGSL parse failed: {err}"));
            let mut validator = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            );
            validator
                .validate(&module)
                .unwrap_or_else(|err| panic!("{label} WGSL validation failed: {err}"));
        }
    }

    #[test]
    fn soak_500_frames_bounded_pool() {
        // CI-executed (WARP software adapter); loud failure like
        // parity when no adapter exists — never a vacuous pass.
        let comp = WgpuCompositor::new()
            .expect("wgpu adapter unavailable in test environment (CI software adapter expected)");
        let base = layer(solid(320, 180, [120, 90, 200, 255]), BlendMode::Normal, 1.0);
        for i in 0..500 {
            let mut t = LayerTransform::default();
            t.pos_x = (i % 7) as f32;
            t.rotation_deg = (i % 13) as f32;
            let top = layer(solid(160, 90, [40, 200, 90, 255]), BlendMode::Multiply, 0.8)
                .with_transform(t)
                .unwrap();
            comp.composite_inner(
                &[base.clone(), top],
                CanvasSize::new(320, 180).unwrap(),
                MediaTime::ZERO,
                None,
            )
            .unwrap();
        }
        assert!(
            comp.pooled_texture_count() <= 16,
            "pool grew unbounded: {}",
            comp.pooled_texture_count()
        );
    }
}
