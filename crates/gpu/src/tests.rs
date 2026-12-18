use super::*;
use crate::shaders::{ADJUST_WGSL, GRADE_WGSL, LAYER_WGSL, SCOPES_WGSL};
use std::sync::Arc;
use vicut_core::{BlendMode, MaskKind, MediaTime, TransitionDirection, TransitionType};
use vicut_engine_api::{
    CanvasSize, ChromaKeyParams, CompositeLayer, Compositor, LayerTransform, LayerTransition,
    Lut3d, MaskParams, VideoFrame,
};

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

/// Patterned frame (per-pixel gradient) so spatial transitions
/// (wipe/slide/zoom/blur) are actually exercised — solid colors
/// cannot distinguish a positioned reveal from a plain fade.
fn patterned(w: u32, h: u32, base: u8) -> VideoFrame {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            px.extend_from_slice(&[
                base.wrapping_add((x * 16) as u8),
                base.wrapping_add((y * 16) as u8),
                base.wrapping_add(((x + y) * 8) as u8),
                255,
            ]);
        }
    }
    VideoFrame::new(w, h, MediaTime::ZERO, px).unwrap()
}

/// PR-A1 registry sweep: every shipped transition kind (core
/// `TransitionType::ALL`) at progress 0.25/0.5/0.75 on patterned
/// 16x16 layers must match between reference and wgpu within ±1.
/// Wipe/Slide additionally sweep all four directions at 0.5.
#[test]
fn parity_transitions_progress_sweep() {
    for kind in TransitionType::ALL {
        for progress in [0.25f32, 0.5, 0.75] {
            let layers = vec![
                layer(patterned(16, 16, 30), BlendMode::Normal, 1.0),
                layer(patterned(16, 16, 90), BlendMode::Normal, 1.0)
                    .with_transition(LayerTransition {
                        kind,
                        direction: TransitionDirection::Left,
                        progress,
                    })
                    .unwrap(),
            ];
            assert_parity(&layers, 16, 16);
        }
    }
    for kind in [TransitionType::Wipe, TransitionType::Slide] {
        for direction in [
            TransitionDirection::Left,
            TransitionDirection::Right,
            TransitionDirection::Up,
            TransitionDirection::Down,
        ] {
            let layers = vec![
                layer(patterned(16, 16, 30), BlendMode::Normal, 1.0),
                layer(patterned(16, 16, 90), BlendMode::Normal, 1.0)
                    .with_transition(LayerTransition {
                        kind,
                        direction,
                        progress: 0.5,
                    })
                    .unwrap(),
            ];
            assert_parity(&layers, 16, 16);
        }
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
