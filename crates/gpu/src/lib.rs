//! `vicut-gpu` — V2 compositor crate.
//!
//! Phase 0 ships [`ReferenceCompositor`], a small CPU reference
//! implementation of the `vicut_engine_api::Compositor` contract. It is the
//! golden model Phase 2's wgpu/WGSL compositor must pixel-match in headless
//! parity tests (preview == export, same trait, same [`CompositeLayer`]s).
//!
//! Phase 0 limits (honest, documented — not silent placeholders):
//! - every layer must already be canvas-sized; scaling/rotation/crop/anchor
//!   transforms arrive with the Phase 2 shader graph,
//! - blending runs per-pixel on the CPU; it is a correctness reference,
//!   not the 60 fps path.

use vicut_core::{BlendMode, MediaTime};
use vicut_engine_api::{
    CanvasSize, CompositeLayer, Compositor, EngineError, EngineResult, VideoFrame,
};

/// CPU reference compositor over BGRA frames (see crate docs for limits).
#[derive(Clone, Copy, Debug, Default)]
pub struct ReferenceCompositor;

impl Compositor for ReferenceCompositor {
    fn composite(
        &self,
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
    ) -> EngineResult<VideoFrame> {
        canvas.validate()?;
        let expected_len = canvas.byte_len()?;
        let pixel_count = canvas.pixel_count()?;
        // Bounded allocation: validate() enforces the engine pixel
        // ceiling, and try_reserve turns any residual allocation failure
        // into a typed error instead of a capacity-overflow panic.
        let mut out: Vec<u8> = Vec::new();
        out.try_reserve_exact(expected_len)
            .map_err(|_| EngineError::InvalidArgument("frame allocation failed for canvas size"))?;
        out.resize(expected_len, 0);

        for layer in layers {
            if !layer.opacity.is_finite() || !(0.0..=1.0).contains(&layer.opacity) {
                return Err(EngineError::InvalidArgument(
                    "layer opacity must be finite and in 0..=1",
                ));
            }
            if layer.frame.width != canvas.width || layer.frame.height != canvas.height {
                return Err(EngineError::InvalidArgument(
                    "reference compositor requires canvas-sized layers (transforms land in Phase 2)",
                ));
            }
            if layer.frame.bgra.len() != expected_len {
                return Err(EngineError::FrameLengthMismatch {
                    expected: expected_len,
                    actual: layer.frame.bgra.len(),
                });
            }

            for pixel in 0..pixel_count {
                let i = pixel * 4;
                let src_alpha = f32::from(layer.frame.bgra[i + 3]) / 255.0 * layer.opacity;
                if src_alpha <= 0.0 {
                    continue;
                }
                let dst_alpha = f32::from(out[i + 3]) / 255.0;
                let out_alpha = src_alpha + dst_alpha * (1.0 - src_alpha);
                for channel in 0..3 {
                    let src = f32::from(layer.frame.bgra[i + channel]) / 255.0;
                    let dst = f32::from(out[i + channel]) / 255.0;
                    // CSS/PDF separable blend compositing:
                    //   co = αs(1−αb)·Cs + αs·αb·B(Cb,Cs) + (1−αs)·αb·Cb
                    // The blended colour only contributes where both
                    // layers are present; treating it as source-over
                    // (the previous formula) blacked out Multiply/
                    // Overlay/Darken over transparent destinations.
                    let blended = blend_channel(layer.blend, src, dst);
                    let composite = src_alpha * (1.0 - dst_alpha) * src
                        + src_alpha * dst_alpha * blended
                        + (1.0 - src_alpha) * dst_alpha * dst;
                    let value = if out_alpha > 0.0 {
                        composite / out_alpha
                    } else {
                        0.0
                    };
                    out[i + channel] = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
                out[i + 3] = (out_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(bgra: [u8; 4], blend: BlendMode, opacity: f32) -> CompositeLayer {
        let frame = VideoFrame::new(1, 1, MediaTime::ZERO, bgra.to_vec()).unwrap();
        CompositeLayer::new(frame, blend, opacity).unwrap()
    }

    fn canvas_1x1() -> CanvasSize {
        CanvasSize::new(1, 1).unwrap()
    }

    fn composite(
        layers: &[CompositeLayer],
        canvas: CanvasSize,
        at: MediaTime,
    ) -> EngineResult<VideoFrame> {
        ReferenceCompositor.composite(layers, canvas, at)
    }

    #[test]
    fn empty_layers_produce_transparent_frame_at_timestamp() {
        let out = composite(&[], canvas_1x1(), MediaTime::from_seconds(1.25)).unwrap();
        assert_eq!(out.bgra, vec![0, 0, 0, 0]);
        assert_eq!(out.pts.as_ticks(), 150_000);
    }

    #[test]
    fn opaque_normal_layer_replaces_canvas() {
        // BGRA red.
        let out = composite(
            &[layer([0, 0, 255, 255], BlendMode::Normal, 1.0)],
            canvas_1x1(),
            MediaTime::ZERO,
        )
        .unwrap();
        assert_eq!(out.bgra, vec![0, 0, 255, 255]);
    }

    #[test]
    fn half_opacity_blends_with_opaque_base() {
        // BGRA blue base, half-opacity red over it -> equal mix, opaque out.
        let out = composite(
            &[
                layer([255, 0, 0, 255], BlendMode::Normal, 1.0),
                layer([0, 0, 255, 255], BlendMode::Normal, 0.5),
            ],
            canvas_1x1(),
            MediaTime::ZERO,
        )
        .unwrap();
        assert_eq!(out.bgra, vec![128, 0, 128, 255]);
    }

    #[test]
    fn multiply_and_screen_follow_their_formulas() {
        let white = layer([255, 255, 255, 255], BlendMode::Normal, 1.0);
        let black_multiply = layer([0, 0, 0, 255], BlendMode::Multiply, 1.0);
        let out = composite(
            &[white.clone(), black_multiply],
            canvas_1x1(),
            MediaTime::ZERO,
        )
        .unwrap();
        assert_eq!(out.bgra, vec![0, 0, 0, 255]);

        let black_screen = layer([0, 0, 0, 255], BlendMode::Screen, 1.0);
        let out = composite(&[white, black_screen], canvas_1x1(), MediaTime::ZERO).unwrap();
        assert_eq!(out.bgra, vec![255, 255, 255, 255]);
    }

    #[test]
    fn zero_opacity_layer_is_a_no_op() {
        let out = composite(
            &[layer([0, 0, 255, 255], BlendMode::Normal, 0.0)],
            canvas_1x1(),
            MediaTime::ZERO,
        )
        .unwrap();
        assert_eq!(out.bgra, vec![0, 0, 0, 0]);
    }

    #[test]
    fn separable_modes_over_transparent_destination_keep_source() {
        // Regression (A09): the blended term must vanish where the
        // destination is transparent, leaving the source colour — the
        // previous source-over formula blacked these out.
        for mode in [BlendMode::Multiply, BlendMode::Overlay, BlendMode::Darken] {
            let out = composite(
                &[layer([0, 0, 255, 255], mode, 1.0)],
                canvas_1x1(),
                MediaTime::ZERO,
            )
            .unwrap();
            assert_eq!(out.bgra, vec![0, 0, 255, 255], "{mode:?} over transparent");
        }
    }

    #[test]
    fn separable_blend_with_semi_transparent_destination() {
        // dst: B=51 (0.2), A=128 (~0.502); src: B=255 (1.0), A=128, Multiply.
        // co = αs(1−αb)·1 + αs·αb·0.2 + (1−αs)·αb·0.2 ≈ 0.3504
        // αo ≈ 0.7519 -> B ≈ 119, A ≈ 192 (CSS compositing formula).
        let out = composite(
            &[
                layer([51, 0, 0, 128], BlendMode::Normal, 1.0),
                layer([255, 0, 0, 128], BlendMode::Multiply, 1.0),
            ],
            canvas_1x1(),
            MediaTime::ZERO,
        )
        .unwrap();
        assert_eq!(out.bgra, vec![119, 0, 0, 192]);
    }

    #[test]
    fn oversized_canvas_is_rejected_before_allocation() {
        // 100_000x100_000 would attempt a 40 GB frame; validate() must
        // reject it via the engine pixel ceiling instead of panicking.
        assert!(CanvasSize::new(100_000, 100_000).is_err());
    }

    #[test]
    fn mismatched_layer_size_is_an_error_not_a_crop() {
        let big = VideoFrame::new(2, 1, MediaTime::ZERO, vec![0; 8]).unwrap();
        let layer = CompositeLayer::new(big, BlendMode::Normal, 1.0).unwrap();
        assert!(matches!(
            composite(&[layer], canvas_1x1(), MediaTime::ZERO),
            Err(EngineError::InvalidArgument(_))
        ));
    }
}
