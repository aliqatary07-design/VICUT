//! Pure-Rust multi-layer BGRA compositor for preview frames.
//!
//! Layers are letterbox-fitted (`contain`, aspect-preserving, centered)
//! onto an opaque canvas and blended bottom-to-top with Porter-Duff
//! `source-over`, scaled by per-layer opacity. Sampling is bilinear
//! (degrading to exact copy at native size). No allocations beyond the
//! output buffer and two small per-axis sampling tables per layer.

use crate::decode::DecodedFrame;
use crate::error::MediaError;

/// One decoded frame to paint onto the canvas.
///
/// `frame` is straight-alpha BGRA (as produced by [`crate::decode`]);
/// `opacity` scales its alpha (clamped to `0.0..=1.0`, `<= 0.0` skipped);
/// `z_index` orders painting ascending (lowest first / bottom).
#[derive(Debug, Clone, Copy)]
pub struct CompositeLayer<'a> {
    pub frame: &'a DecodedFrame,
    pub opacity: f32,
    pub z_index: i32,
}

fn invalid(reason: impl Into<String>) -> MediaError {
    MediaError::InvalidComposite {
        reason: reason.into(),
    }
}

/// Parse `#RRGGBB` (leading `#` optional) into `(r, g, b)`.
fn parse_background_hex(hex: &str) -> Result<(u8, u8, u8), MediaError> {
    let digits = hex.strip_prefix('#').unwrap_or(hex);
    if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(invalid(format!("background {hex:?} is not #RRGGBB")));
    }
    let parse = |pair: &str| u8::from_str_radix(pair, 16).expect("validated hex pair");
    Ok((
        parse(&digits[0..2]),
        parse(&digits[2..4]),
        parse(&digits[4..6]),
    ))
}

/// Composite `layers` onto a `canvas_w` × `canvas_h` opaque canvas filled
/// with `background_hex` (`#RRGGBB`).
pub fn composite_layers(
    canvas_w: u32,
    canvas_h: u32,
    background_hex: &str,
    layers: &[CompositeLayer<'_>],
) -> Result<DecodedFrame, MediaError> {
    if canvas_w == 0 || canvas_h == 0 {
        return Err(invalid(format!(
            "canvas {canvas_w}x{canvas_h} must be positive"
        )));
    }
    let (r, g, b) = parse_background_hex(background_hex)?;
    let pixel_count = (canvas_w as usize)
        .checked_mul(canvas_h as usize)
        .ok_or_else(|| invalid("canvas size overflow"))?;
    let mut out = vec![0u8; pixel_count * 4];
    for px in out.chunks_exact_mut(4) {
        px[0] = b;
        px[1] = g;
        px[2] = r;
        px[3] = 255;
    }

    // Bottom-to-top; stable so equal z keeps caller order.
    let mut order: Vec<&CompositeLayer<'_>> = layers.iter().collect();
    order.sort_by_key(|layer| layer.z_index);

    for layer in order {
        if !(layer.opacity > 0.0) {
            continue;
        }
        let opacity = layer.opacity.clamp(0.0, 1.0);
        blend_layer(&mut out, canvas_w, canvas_h, layer.frame, opacity)?;
    }

    Ok(DecodedFrame {
        width: canvas_w,
        height: canvas_h,
        bgra: out,
    })
}

/// Letterbox-fit `frame` onto the canvas and source-over blend it.
fn blend_layer(
    out: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    frame: &DecodedFrame,
    opacity: f32,
) -> Result<(), MediaError> {
    let (fw, fh) = (frame.width, frame.height);
    if fw == 0 || fh == 0 || frame.bgra.len() != (fw as usize) * (fh as usize) * 4 {
        return Err(invalid(format!(
            "layer frame {fw}x{fh} has {} bytes (expected {})",
            frame.bgra.len(),
            (fw as usize) * (fh as usize) * 4
        )));
    }
    // `contain` fit, centered. Native size degrades to identity.
    let scale = (canvas_w as f64 / fw as f64).min(canvas_h as f64 / fh as f64);
    let fit_w = ((fw as f64 * scale).round() as u32).clamp(1, canvas_w);
    let fit_h = ((fh as f64 * scale).round() as u32).clamp(1, canvas_h);
    let off_x = (canvas_w - fit_w) / 2;
    let off_y = (canvas_h - fit_h) / 2;

    // Per-axis bilinear sampling tables: (lo index, hi index, fraction).
    let sample_axis = |fit: u32, src: u32| -> Vec<(u32, u32, f32)> {
        let step = src as f64 / fit as f64;
        (0..fit)
            .map(|i| {
                let center = ((i as f64 + 0.5) * step - 0.5).clamp(0.0, (src - 1) as f64);
                let lo = center.floor() as u32;
                let hi = (lo + 1).min(src - 1);
                (lo, hi, (center - lo as f64) as f32)
            })
            .collect()
    };
    let xs = sample_axis(fit_w, fw);
    let ys = sample_axis(fit_h, fh);

    let src = &frame.bgra[..];
    let at = |x: u32, y: u32| -> [f32; 4] {
        let i = ((y as usize) * (fw as usize) + x as usize) * 4;
        [
            src[i] as f32,
            src[i + 1] as f32,
            src[i + 2] as f32,
            src[i + 3] as f32,
        ]
    };

    for (dy, &(y0, y1, fy)) in ys.iter().enumerate() {
        let row = ((off_y as usize + dy) * (canvas_w as usize)) * 4 + (off_x as usize) * 4;
        for (dx, &(x0, x1, fx)) in xs.iter().enumerate() {
            let p00 = at(x0, y0);
            let p10 = at(x1, y0);
            let p01 = at(x0, y1);
            let p11 = at(x1, y1);
            let sampled: [f32; 4] = std::array::from_fn(|c| {
                let top = p00[c] * (1.0 - fx) + p10[c] * fx;
                let bottom = p01[c] * (1.0 - fx) + p11[c] * fx;
                top * (1.0 - fy) + bottom * fy
            });
            let dst_i = row + dx * 4;
            let alpha_s = (sampled[3] / 255.0) * opacity;
            if alpha_s <= 0.0 {
                continue;
            }
            let alpha_d = out[dst_i + 3] as f32 / 255.0;
            let alpha_o = alpha_s + alpha_d * (1.0 - alpha_s);
            for c in 0..3 {
                let cs = sampled[c];
                let cd = out[dst_i + c] as f32;
                let co = if alpha_o > 0.0 {
                    (cs * alpha_s + cd * alpha_d * (1.0 - alpha_s)) / alpha_o
                } else {
                    0.0
                };
                out[dst_i + c] = co.round().clamp(0.0, 255.0) as u8;
            }
            out[dst_i + 3] = (alpha_o * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, bgra: [u8; 4]) -> DecodedFrame {
        let mut frame = DecodedFrame {
            width,
            height,
            bgra: Vec::with_capacity((width * height * 4) as usize),
        };
        for _ in 0..(width * height) {
            frame.bgra.extend_from_slice(&bgra);
        }
        frame
    }

    fn pixel(frame: &DecodedFrame, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * frame.width + x) * 4) as usize;
        [
            frame.bgra[i],
            frame.bgra[i + 1],
            frame.bgra[i + 2],
            frame.bgra[i + 3],
        ]
    }

    const RED: [u8; 4] = [0, 0, 255, 255]; // BGRA
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [255, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    #[test]
    fn background_fill_parses_hex_and_sets_opaque_alpha() {
        let out = composite_layers(4, 2, "#112233", &[]).expect("composite");
        assert_eq!((out.width, out.height), (4, 2));
        for y in 0..2 {
            for x in 0..4 {
                assert_eq!(pixel(&out, x, y), [0x33, 0x22, 0x11, 255]);
            }
        }
        // Bare hex without '#' is accepted too.
        let out = composite_layers(1, 1, "000000", &[]).expect("composite");
        assert_eq!(pixel(&out, 0, 0), [0, 0, 0, 255]);
    }

    #[test]
    fn opaque_top_layer_replaces_bottom() {
        let bottom = solid(2, 2, RED);
        let top = solid(2, 2, BLUE);
        let out = composite_layers(
            2,
            2,
            "#000000",
            &[
                CompositeLayer {
                    frame: &bottom,
                    opacity: 1.0,
                    z_index: 0,
                },
                CompositeLayer {
                    frame: &top,
                    opacity: 1.0,
                    z_index: 1,
                },
            ],
        )
        .expect("composite");
        for y in 0..2 {
            for x in 0..2 {
                assert_eq!(pixel(&out, x, y), BLUE);
            }
        }
    }

    #[test]
    fn fifty_percent_opacity_blends_accurately() {
        let bottom = solid(1, 1, RED);
        let top = solid(1, 1, WHITE);
        let out = composite_layers(
            1,
            1,
            "#000000",
            &[
                CompositeLayer {
                    frame: &bottom,
                    opacity: 1.0,
                    z_index: 0,
                },
                CompositeLayer {
                    frame: &top,
                    opacity: 0.5,
                    z_index: 1,
                },
            ],
        )
        .expect("composite");
        // R stays 255; G/B are the midpoint (127.5 rounds to 128); opaque.
        assert_eq!(pixel(&out, 0, 0), [128, 128, 255, 255]);
    }

    #[test]
    fn letterbox_fit_centers_with_aspect_preserved() {
        // 2x2 source into 8x4 canvas: scale 2 => 4x4 fit, x offset 2.
        let layer = solid(2, 2, GREEN);
        let out = composite_layers(
            8,
            4,
            "#000000",
            &[CompositeLayer {
                frame: &layer,
                opacity: 1.0,
                z_index: 0,
            }],
        )
        .expect("composite");
        for y in 0..4 {
            assert_eq!(pixel(&out, 0, y), [0, 0, 0, 255], "left bar at y={y}");
            assert_eq!(pixel(&out, 1, y), [0, 0, 0, 255], "left bar at y={y}");
            assert_eq!(pixel(&out, 6, y), [0, 0, 0, 255], "right bar at y={y}");
            assert_eq!(pixel(&out, 7, y), [0, 0, 0, 255], "right bar at y={y}");
            for x in 2..6 {
                assert_eq!(pixel(&out, x, y), GREEN, "covered at x={x} y={y}");
            }
        }
    }

    #[test]
    fn z_order_sorts_regardless_of_input_order() {
        let low = solid(1, 1, RED);
        let high = solid(1, 1, BLUE);
        let out = composite_layers(
            1,
            1,
            "#000000",
            &[
                CompositeLayer {
                    frame: &high,
                    opacity: 1.0,
                    z_index: 5,
                },
                CompositeLayer {
                    frame: &low,
                    opacity: 1.0,
                    z_index: -1,
                },
            ],
        )
        .expect("composite");
        assert_eq!(pixel(&out, 0, 0), BLUE);
    }

    #[test]
    fn zero_opacity_layer_is_skipped() {
        let layer = solid(2, 2, WHITE);
        let out = composite_layers(
            2,
            2,
            "#102030",
            &[CompositeLayer {
                frame: &layer,
                opacity: 0.0,
                z_index: 0,
            }],
        )
        .expect("composite");
        for y in 0..2 {
            for x in 0..2 {
                assert_eq!(pixel(&out, x, y), [0x30, 0x20, 0x10, 255]);
            }
        }
    }

    #[test]
    fn invalid_inputs_are_errors_not_panics() {
        assert!(composite_layers(0, 4, "#000000", &[]).is_err());
        assert!(composite_layers(4, 4, "not-a-color", &[]).is_err());
        assert!(composite_layers(4, 4, "#12345", &[]).is_err());
        let bad = DecodedFrame {
            width: 2,
            height: 2,
            bgra: vec![0; 3],
        };
        let err = composite_layers(
            4,
            4,
            "#000000",
            &[CompositeLayer {
                frame: &bad,
                opacity: 1.0,
                z_index: 0,
            }],
        );
        assert!(err.is_err());
    }
}
