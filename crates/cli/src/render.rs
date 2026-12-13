//! Headless render plan — same schema as desktop/web for deterministic rendering.
//!
//! The canonical [`RenderPlan`] model, timeline evaluation (track order,
//! compound expansion, multicam resolution, sorting) and plan JSON/EDL
//! printers live in [`vicut_core::render_plan`]. This module keeps the CLI's
//! own JSON dialect for clip payloads (its serializers below) and delegates
//! everything else to the shared implementation, so the CLI and the desktop
//! app cannot drift apart.

use serde_json::Value;
use vicut_core::Project;
use vicut_core::render_plan::{RenderJson, RenderPlan, build_render_plan as build_shared_plan};

pub use vicut_core::render_plan::{hash_render_plan, render_plan_to_edl, render_plan_to_json};

/// Snapshot everything a renderer needs (pure; never touches UI state).
#[must_use]
pub fn build_render_plan(project: &Project) -> RenderPlan {
    build_shared_plan(project, &CliRenderJson)
}

/// CLI JSON dialect for the shared render plan.
struct CliRenderJson;

impl RenderJson for CliRenderJson {
    fn keyframes(&self, keyframes: &[vicut_core::motion::Keyframe]) -> Value {
        Value::Object(keyframes_to_json(keyframes))
    }

    fn effect(&self, effect: &vicut_core::Effect) -> Value {
        effect_to_json(effect)
    }

    fn transform(&self, transform: &vicut_core::ClipTransform) -> Option<Value> {
        transform_to_json(transform)
    }

    fn time_map(&self, time_map: &vicut_core::ClipTimeMap) -> Option<Value> {
        time_map_to_json(time_map)
    }

    fn text(&self, text: &vicut_core::TextStyle) -> Value {
        text_style_to_json(text)
    }

    fn caption_style(&self, style: &vicut_core::CaptionStyle) -> Value {
        caption_style_to_json(style)
    }
}

// --- JSON serializers (mirror desktop project_file.rs) ---

fn keyframes_to_json(keyframes: &[vicut_core::motion::Keyframe]) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    for kf in keyframes {
        let prop_str = match kf.prop {
            vicut_core::motion::AnimProp::Opacity => "opacity",
            vicut_core::motion::AnimProp::Scale => "scale",
            vicut_core::motion::AnimProp::ScaleX => "scaleX",
            vicut_core::motion::AnimProp::ScaleY => "scaleY",
            vicut_core::motion::AnimProp::X => "x",
            vicut_core::motion::AnimProp::Y => "y",
            vicut_core::motion::AnimProp::Rotation => "rotation",
            vicut_core::motion::AnimProp::AnchorX => "anchorX",
            vicut_core::motion::AnimProp::AnchorY => "anchorY",
        };
        let entry = map
            .entry(prop_str.to_string())
            .or_insert_with(|| serde_json::json!([]));
        if let Some(arr) = entry.as_array_mut() {
            let easing_str = match &kf.easing {
                vicut_core::motion::Easing::Linear => "linear",
                vicut_core::motion::Easing::EaseIn => "easeIn",
                vicut_core::motion::Easing::EaseOut => "easeOut",
                vicut_core::motion::Easing::EaseInOut => "easeInOut",
                vicut_core::motion::Easing::Step => "step",
                vicut_core::motion::Easing::EaseInCubic => "easeInCubic",
                vicut_core::motion::Easing::EaseOutCubic => "easeOutCubic",
                vicut_core::motion::Easing::EaseInOutCubic => "easeInOutCubic",
                vicut_core::motion::Easing::Smooth => "smooth",
                vicut_core::motion::Easing::Bezier { x1, y1, x2, y2 } => {
                    let obj = serde_json::json!({
                        "id": kf.id,
                        "time": kf.time.as_ticks(),
                        "value": kf.value,
                        "easing": "bezier",
                        "handles": { "x1": x1, "y1": y1, "x2": x2, "y2": y2 },
                    });
                    arr.push(obj);
                    continue;
                }
            };
            arr.push(serde_json::json!({
                "id": kf.id,
                "time": kf.time.as_ticks(),
                "value": kf.value,
                "easing": easing_str,
            }));
        }
    }
    map
}

fn effect_to_json(effect: &vicut_core::Effect) -> Value {
    let type_str = match effect.effect_type {
        vicut_core::EffectType::Blur => "blur",
        vicut_core::EffectType::Brightness => "brightness",
        vicut_core::EffectType::Contrast => "contrast",
        vicut_core::EffectType::Grayscale => "grayscale",
        vicut_core::EffectType::Saturate => "saturate",
        vicut_core::EffectType::Sharpen => "sharpen",
        vicut_core::EffectType::Exposure => "exposure",
        vicut_core::EffectType::Temperature => "temperature",
        vicut_core::EffectType::Tint => "tint",
        vicut_core::EffectType::Vignette => "vignette",
        vicut_core::EffectType::Grain => "grain",
        vicut_core::EffectType::Chroma => "chroma",
        vicut_core::EffectType::Hsl => "hsl",
        vicut_core::EffectType::Curves => "curves",
        vicut_core::EffectType::Wheels => "wheels",
        vicut_core::EffectType::Lut => "lut",
        vicut_core::EffectType::Highlights => "highlights",
        vicut_core::EffectType::Shadows => "shadows",
        vicut_core::EffectType::Whites => "whites",
        vicut_core::EffectType::Blacks => "blacks",
        vicut_core::EffectType::Vibrance => "vibrance",
    };

    let mut obj = serde_json::json!({
        "id": effect.id,
        "type": type_str,
        "amount": effect.amount,
    });

    if let Some(opacity) = effect.opacity {
        obj["opacity"] = serde_json::json!(opacity);
    }
    if let Some(mask) = &effect.mask {
        obj["mask"] = serde_json::json!({
            "kind": match mask.kind {
                vicut_core::MaskKind::Rect => "rect",
                vicut_core::MaskKind::Ellipse => "ellipse",
            },
            "x": mask.x,
            "y": mask.y,
            "w": mask.w,
            "h": mask.h,
            "feather": mask.feather,
            "invert": mask.invert,
            "rotation": mask.rotation,
        });
    }
    if let Some(params) = &effect.params {
        obj["params"] = effect_params_to_json(params);
    }

    obj
}

fn effect_params_to_json(params: &vicut_core::EffectParams) -> Value {
    let mut obj = serde_json::Map::new();

    if let Some(color) = &params.color {
        obj.insert("color".to_string(), serde_json::json!(color));
    }
    if let Some(smooth) = params.smooth {
        obj.insert("smooth".to_string(), serde_json::json!(smooth));
    }
    if let Some(saturation) = params.saturation {
        obj.insert("saturation".to_string(), serde_json::json!(saturation));
    }
    if let Some(lightness) = params.lightness {
        obj.insert("lightness".to_string(), serde_json::json!(lightness));
    }
    if let Some(lut_preset) = &params.lut_preset {
        obj.insert("lutPreset".to_string(), serde_json::json!(lut_preset));
    }
    if let Some(lut) = &params.lut {
        obj.insert(
            "lut".to_string(),
            serde_json::json!({
                "size": lut.size,
                "table": lut.table,
                "title": lut.title,
            }),
        );
    }
    if let Some(curve) = &params.curve {
        let mut curve_obj = serde_json::Map::new();
        if !curve.master.is_empty() {
            curve_obj.insert("master".to_string(), curve_points_to_json(&curve.master));
        }
        if !curve.r.is_empty() {
            curve_obj.insert("r".to_string(), curve_points_to_json(&curve.r));
        }
        if !curve.g.is_empty() {
            curve_obj.insert("g".to_string(), curve_points_to_json(&curve.g));
        }
        if !curve.b.is_empty() {
            curve_obj.insert("b".to_string(), curve_points_to_json(&curve.b));
        }
        if !curve_obj.is_empty() {
            obj.insert("curve".to_string(), serde_json::Value::Object(curve_obj));
        }
    }
    if let Some(wheels) = &params.wheels {
        obj.insert(
            "wheels".to_string(),
            serde_json::json!({
                "lift": wheels.lift,
                "gamma": wheels.gamma,
                "gain": wheels.gain,
            }),
        );
    }

    serde_json::Value::Object(obj)
}

fn curve_points_to_json(points: &[vicut_core::CurvePoint]) -> Value {
    Value::Array(
        points
            .iter()
            .map(|p| serde_json::json!({ "x": p.x, "y": p.y }))
            .collect(),
    )
}

fn transform_to_json(transform: &vicut_core::ClipTransform) -> Option<Value> {
    let mut obj = serde_json::Map::new();
    let mut has_any = false;
    macro_rules! opt {
        ($name:expr, $val:expr) => {
            if let Some(v) = $val {
                obj.insert($name.to_string(), serde_json::json!(v));
                has_any = true;
            }
        };
    }
    opt!("x", transform.x);
    opt!("y", transform.y);
    opt!("scale", transform.scale);
    opt!("scaleX", transform.scale_x);
    opt!("scaleY", transform.scale_y);
    opt!("rotation", transform.rotation);
    opt!("anchorX", transform.anchor_x);
    opt!("anchorY", transform.anchor_y);
    opt!("opacity", transform.opacity);
    opt!("cropLeft", transform.crop_left);
    opt!("cropTop", transform.crop_top);
    opt!("cropRight", transform.crop_right);
    opt!("cropBottom", transform.crop_bottom);
    if transform.flip_h {
        obj.insert("flipH".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if transform.flip_v {
        obj.insert("flipV".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if transform.blend != vicut_core::BlendMode::Normal {
        obj.insert(
            "blend".to_string(),
            serde_json::json!(match transform.blend {
                vicut_core::BlendMode::Normal => "normal",
                vicut_core::BlendMode::Multiply => "multiply",
                vicut_core::BlendMode::Screen => "screen",
                vicut_core::BlendMode::Overlay => "overlay",
                vicut_core::BlendMode::Darken => "darken",
                vicut_core::BlendMode::Lighten => "lighten",
                vicut_core::BlendMode::Difference => "difference",
            }),
        );
        has_any = true;
    }
    if has_any {
        Some(Value::Object(obj))
    } else {
        None
    }
}

fn time_map_to_json(time_map: &vicut_core::ClipTimeMap) -> Option<Value> {
    let mut obj = serde_json::Map::new();
    let mut has_any = false;
    if time_map.reverse {
        obj.insert("reverse".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if time_map.freeze {
        obj.insert("freeze".to_string(), serde_json::json!(true));
        has_any = true;
    }
    if let Some(freeze_offset) = time_map.freeze_offset {
        obj.insert(
            "freezeOffset".to_string(),
            serde_json::json!(freeze_offset.as_ticks()),
        );
        has_any = true;
    }
    if !time_map.speed_keys.is_empty() {
        obj.insert(
            "speedKeys".to_string(),
            Value::Array(
                time_map
                    .speed_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({
                            "id": k.id, "time": k.time.as_ticks(), "speed": k.speed,
                        })
                    })
                    .collect(),
            ),
        );
        has_any = true;
    }
    if !time_map.remap_keys.is_empty() {
        obj.insert(
            "remapKeys".to_string(),
            Value::Array(
                time_map
                    .remap_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({
                            "id": k.id, "time": k.time.as_ticks(), "source": k.source.as_ticks(),
                        })
                    })
                    .collect(),
            ),
        );
        has_any = true;
    }
    if has_any {
        Some(Value::Object(obj))
    } else {
        None
    }
}

fn text_style_to_json(text: &vicut_core::TextStyle) -> Value {
    serde_json::json!({
        "text": text.text,
        "fontFamily": text.font_family,
        "fontSizePx": text.font_size_px,
        "fontWeight": text.font_weight,
        "align": match text.align {
            vicut_core::TextAlign::Left => "left",
            vicut_core::TextAlign::Center => "center",
            vicut_core::TextAlign::Right => "right",
        },
        "color": text.color,
        "stroke": text.stroke.as_ref().map(|s| serde_json::json!({
            "color": s.color, "widthPx": s.width_px,
        })),
        "shadow": text.shadow.as_ref().map(|s| serde_json::json!({
            "color": s.color, "blurPx": s.blur_px, "offsetX": s.offset_x, "offsetY": s.offset_y,
        })),
        "background": text.background.as_ref().map(|b| serde_json::json!({
            "color": b.color, "paddingPx": b.padding_px, "radiusPx": b.radius_px,
        })),
        "position": { "x": text.position.x, "y": text.position.y },
        "anchor": text.anchor.as_ref().map(|a| serde_json::json!({ "x": a.x, "y": a.y })),
        "maxWidthFrac": text.max_width_frac,
        "lineHeight": text.line_height,
    })
}

fn caption_style_to_json(style: &vicut_core::CaptionStyle) -> Value {
    serde_json::json!({
        "fontFamily": style.font_family,
        "fontSizePx": style.font_size_px,
        "fontWeight": style.font_weight,
        "align": match style.align {
            vicut_core::TextAlign::Left => "left",
            vicut_core::TextAlign::Center => "center",
            vicut_core::TextAlign::Right => "right",
        },
        "color": style.color,
        "backgroundColor": style.background_color,
        "backgroundOpacity": style.background_opacity,
        "stroke": style.stroke.as_ref().map(|s| serde_json::json!({
            "color": s.color, "widthPx": s.width_px,
        })),
        "shadow": style.shadow.as_ref().map(|s| serde_json::json!({
            "color": s.color, "blurPx": s.blur_px, "offsetX": s.offset_x, "offsetY": s.offset_y,
        })),
        "placement": match style.placement {
            vicut_core::CaptionPlacement::Bottom => "bottom",
            vicut_core::CaptionPlacement::Top => "top",
        },
    })
}
