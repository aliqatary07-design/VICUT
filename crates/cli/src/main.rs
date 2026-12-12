use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use vicut_core::{
    Background, CaptionCue, Clip, ClipTimeMap, ClipTransform, ClipTransition, Marker, Track,
    TrackKind, TransitionDirection, TransitionType,
};
use vicut_core::{FrameRate, Project};

mod commands;
mod project_io;
mod render;

use commands::edl::edl;
use commands::export::export;
use commands::inspect::inspect;
use commands::render_plan::render_plan;
use commands::validate::validate;
use project_io::load_project;

#[derive(Parser, Debug)]
#[command(name = "vicut", version, about = "VICUT headless CLI — project validation, inspection, render, export", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Validate a project file
    Validate {
        /// Path to project JSON file
        #[arg(value_name = "FILE")]
        file: PathBuf,

        /// Output format (json, text)
        #[arg(short, long, default_value = "text")]
        format: String,
    },

    /// Inspect a project file (summary, tracks, clips, duration)
    Inspect {
        /// Path to project JSON file
        #[arg(value_name = "FILE")]
        file: PathBuf,

        /// Output format (json, text)
        #[arg(short, long, default_value = "text")]
        format: String,
    },

    /// Generate a render plan from a project file
    RenderPlan {
        /// Path to project JSON file
        #[arg(value_name = "FILE")]
        file: PathBuf,

        /// Output file (stdout if omitted)
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Output format (json, text)
        #[arg(short, long, default_value = "json")]
        format: String,
    },

    /// Export EDL from a project file
    Edl {
        /// Path to project JSON file
        #[arg(value_name = "FILE")]
        file: PathBuf,

        /// Output file (stdout if omitted)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },

    /// Render/export a project to video (uses native media pipeline)
    Export {
        /// Path to project JSON file
        #[arg(value_name = "FILE")]
        file: PathBuf,

        /// Output video file
        #[arg(short, long)]
        output: PathBuf,

        /// Video codec (h264, hevc, vp9, av1)
        #[arg(long, default_value = "h264")]
        codec: String,

        /// Resolution preset (1080p, 720p, 4k, or WxH)
        #[arg(long, default_value = "source")]
        resolution: String,

        /// Frame rate (e.g., 30, 60, 24)
        #[arg(long)]
        fps: Option<u32>,

        /// Bitrate in Mbps
        #[arg(long)]
        bitrate: Option<u32>,

        /// Audio codec (aac, opus, mp3)
        #[arg(long, default_value = "aac")]
        audio_codec: String,

        /// Audio bitrate in kbps
        #[arg(long, default_value = "128")]
        audio_bitrate: u32,

        /// Only write the render plan (.plan.json) and EDL sidecars; do not encode MP4
        #[arg(long)]
        plan_only: bool,
    },

    /// Create a new project file
    New {
        /// Output file path
        #[arg(short, long)]
        output: PathBuf,

        /// Project name
        #[arg(long, default_value = "Untitled Project")]
        name: String,

        /// Width
        #[arg(long, default_value = "1920")]
        width: u32,

        /// Height
        #[arg(long, default_value = "1080")]
        height: u32,

        /// Frame rate (e.g., 30, 60, 24, 29.97, 23.976)
        #[arg(long, default_value = "30")]
        fps: String,

        /// Main track ID
        #[arg(long, default_value = "main")]
        main_track: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Validate { file, format } => validate(&file, &format),
        Commands::Inspect { file, format } => inspect(&file, &format),
        Commands::RenderPlan {
            file,
            output,
            format,
        } => render_plan(&file, output.as_deref(), &format),
        Commands::Edl { file, output } => edl(&file, output.as_deref()),
        Commands::Export {
            file,
            output,
            codec,
            resolution,
            fps,
            bitrate,
            audio_codec,
            audio_bitrate,
            plan_only,
        } => export(
            &file,
            output,
            codec,
            resolution,
            fps,
            bitrate,
            audio_codec,
            audio_bitrate,
            plan_only,
        ),
        Commands::New {
            output,
            name,
            width,
            height,
            fps,
            main_track,
        } => new_project(output, name, width, height, fps, main_track),
    }
}

fn new_project(
    output: PathBuf,
    name: String,
    width: u32,
    height: u32,
    fps_str: String,
    main_track: String,
) -> Result<()> {
    let fps =
        parse_frame_rate(&fps_str).with_context(|| format!("invalid frame rate: {fps_str}"))?;

    let project = Project::new("proj_1", name, width, height, fps, main_track)
        .context("failed to create project")?;

    let json = serde_json::to_string_pretty(&serde_json::json!({
        "version": 4,
        "project": project_to_json(&project),
    }))
    .context("failed to serialize project")?;

    std::fs::write(&output, json)
        .with_context(|| format!("failed to write project to {}", output.display()))?;

    println!("Created project at {}", output.display());
    Ok(())
}

fn parse_frame_rate(s: &str) -> Result<FrameRate> {
    if s.contains('/') {
        let parts: Vec<&str> = s.split('/').collect();
        if parts.len() != 2 {
            anyhow::bail!("frame rate must be 'num/den' or a known preset");
        }
        let num = parts[0].parse::<u32>()?;
        let den = parts[1].parse::<u32>()?;
        return Ok(FrameRate::new(num, den));
    }

    match s.to_lowercase().as_str() {
        "24" => Ok(FrameRate::fps24()),
        "25" => Ok(FrameRate::fps25()),
        "30" => Ok(FrameRate::fps30()),
        "60" => Ok(FrameRate::fps60()),
        "23.976" | "23976" => Ok(FrameRate::fps23_976()),
        "29.97" | "2997" => Ok(FrameRate::fps29_97()),
        _ => {
            let num = s.parse::<u32>()?;
            Ok(FrameRate::new(num, 1))
        }
    }
}

fn project_to_json(project: &Project) -> serde_json::Value {
    serde_json::json!({
        "id": project.id,
        "name": project.name,
        "width": project.width,
        "height": project.height,
        "fps": {
            "numerator": project.fps.numerator,
            "denominator": project.fps.denominator,
        },
        "tracks": {
            "main": track_to_json(&project.tracks.main),
            "overlay": project.tracks.overlay.iter().map(track_to_json).collect::<Vec<_>>(),
            "audio": project.tracks.audio.iter().map(track_to_json).collect::<Vec<_>>(),
        },
        "captions": project.captions.iter().map(caption_to_json).collect::<Vec<_>>(),
        "captionStyle": project.caption_style.as_ref().map(caption_style_to_json),
        "markers": project.markers.iter().map(marker_to_json).collect::<Vec<_>>(),
        "background": project.background.as_ref().map(background_to_json),
        "transitions": project.transitions.iter().map(transition_to_json).collect::<Vec<_>>(),
    })
}

fn track_to_json(track: &Track) -> serde_json::Value {
    serde_json::json!({
        "id": track.id,
        "kind": match track.kind {
            TrackKind::Main => "main",
            TrackKind::Overlay => "overlay",
            TrackKind::Audio => "audio",
        },
        "name": track.name,
        "muted": track.muted,
        "locked": track.locked,
        "visible": track.visible,
        "solo": track.solo,
        "clips": track.clips.iter().map(clip_to_json).collect::<Vec<_>>(),
    })
}

fn clip_to_json(clip: &Clip) -> serde_json::Value {
    serde_json::json!({
        "id": clip.id,
        "trackId": clip.track_id,
        "name": clip.name,
        "start": clip.start.as_ticks(),
        "duration": clip.duration.as_ticks(),
        "sourceIn": clip.source_in.as_ticks(),
        "speed": clip.speed,
        "volume": clip.volume,
        "fadeInTicks": clip.fade_in.as_ticks(),
        "fadeOutTicks": clip.fade_out.as_ticks(),
        "assetId": clip.asset_id,
        "keyframes": keyframes_to_json(&clip.keyframes),
        "effects": clip.effects.iter().map(effect_to_json).collect::<Vec<_>>(),
        "transform": transform_to_json(&clip.transform),
        "timeMap": time_map_to_json(&clip.time_map),
        "text": clip.text.as_ref().map(text_style_to_json),
        "compound": clip.compound.as_ref().map(compound_to_json),
        "adjustment": clip.adjustment.as_ref().map(adjustment_to_json),
        "tracking": clip.tracking.as_ref().map(tracking_to_json),
        "multicam": clip.multicam.as_ref().map(multicam_to_json),
        "linkGroup": clip.link_group_id,
        "colorLabel": clip.color_label,
    })
}

fn keyframes_to_json(keyframes: &[vicut_core::motion::Keyframe]) -> serde_json::Value {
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
    serde_json::Value::Object(map)
}

fn effect_to_json(effect: &vicut_core::Effect) -> serde_json::Value {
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
        });
    }
    if let Some(params) = &effect.params {
        obj["params"] = effect_params_to_json(params);
    }

    obj
}

fn effect_params_to_json(params: &vicut_core::EffectParams) -> serde_json::Value {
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

fn curve_points_to_json(points: &[vicut_core::CurvePoint]) -> serde_json::Value {
    serde_json::Value::Array(
        points
            .iter()
            .map(|p| serde_json::json!({ "x": p.x, "y": p.y }))
            .collect(),
    )
}

fn transform_to_json(transform: &ClipTransform) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    if let Some(x) = transform.x {
        obj.insert("x".to_string(), serde_json::json!(x));
    }
    if let Some(y) = transform.y {
        obj.insert("y".to_string(), serde_json::json!(y));
    }
    if let Some(scale) = transform.scale {
        obj.insert("scale".to_string(), serde_json::json!(scale));
    }
    if let Some(scale_x) = transform.scale_x {
        obj.insert("scaleX".to_string(), serde_json::json!(scale_x));
    }
    if let Some(scale_y) = transform.scale_y {
        obj.insert("scaleY".to_string(), serde_json::json!(scale_y));
    }
    if let Some(rotation) = transform.rotation {
        obj.insert("rotation".to_string(), serde_json::json!(rotation));
    }
    if let Some(anchor_x) = transform.anchor_x {
        obj.insert("anchorX".to_string(), serde_json::json!(anchor_x));
    }
    if let Some(anchor_y) = transform.anchor_y {
        obj.insert("anchorY".to_string(), serde_json::json!(anchor_y));
    }
    if let Some(opacity) = transform.opacity {
        obj.insert("opacity".to_string(), serde_json::json!(opacity));
    }
    if let Some(crop_left) = transform.crop_left {
        obj.insert("cropLeft".to_string(), serde_json::json!(crop_left));
    }
    if let Some(crop_top) = transform.crop_top {
        obj.insert("cropTop".to_string(), serde_json::json!(crop_top));
    }
    if let Some(crop_right) = transform.crop_right {
        obj.insert("cropRight".to_string(), serde_json::json!(crop_right));
    }
    if let Some(crop_bottom) = transform.crop_bottom {
        obj.insert("cropBottom".to_string(), serde_json::json!(crop_bottom));
    }
    if transform.flip_h {
        obj.insert("flipH".to_string(), serde_json::json!(true));
    }
    if transform.flip_v {
        obj.insert("flipV".to_string(), serde_json::json!(true));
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
    }
    serde_json::Value::Object(obj)
}

fn time_map_to_json(time_map: &ClipTimeMap) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    if time_map.reverse {
        obj.insert("reverse".to_string(), serde_json::json!(true));
    }
    if time_map.freeze {
        obj.insert("freeze".to_string(), serde_json::json!(true));
    }
    if let Some(freeze_offset) = time_map.freeze_offset {
        obj.insert(
            "freezeOffset".to_string(),
            serde_json::json!(freeze_offset.as_ticks()),
        );
    }
    if !time_map.speed_keys.is_empty() {
        obj.insert(
            "speedKeys".to_string(),
            serde_json::Value::Array(
                time_map
                    .speed_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({
                            "id": k.id,
                            "time": k.time.as_ticks(),
                            "speed": k.speed,
                        })
                    })
                    .collect(),
            ),
        );
    }
    if !time_map.remap_keys.is_empty() {
        obj.insert(
            "remapKeys".to_string(),
            serde_json::Value::Array(
                time_map
                    .remap_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({
                            "id": k.id,
                            "time": k.time.as_ticks(),
                            "source": k.source.as_ticks(),
                        })
                    })
                    .collect(),
            ),
        );
    }
    serde_json::Value::Object(obj)
}

fn text_style_to_json(text: &vicut_core::TextStyle) -> serde_json::Value {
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
            "color": s.color,
            "widthPx": s.width_px,
        })),
        "shadow": text.shadow.as_ref().map(|s| serde_json::json!({
            "color": s.color,
            "blurPx": s.blur_px,
            "offsetX": s.offset_x,
            "offsetY": s.offset_y,
        })),
        "background": text.background.as_ref().map(|b| serde_json::json!({
            "color": b.color,
            "paddingPx": b.padding_px,
            "radiusPx": b.radius_px,
        })),
        "position": { "x": text.position.x, "y": text.position.y },
        "anchor": text.anchor.as_ref().map(|a| serde_json::json!({ "x": a.x, "y": a.y })),
        "maxWidthFrac": text.max_width_frac,
        "lineHeight": text.line_height,
    })
}

fn caption_style_to_json(style: &vicut_core::CaptionStyle) -> serde_json::Value {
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
            "color": s.color,
            "widthPx": s.width_px,
        })),
        "shadow": style.shadow.as_ref().map(|s| serde_json::json!({
            "color": s.color,
            "blurPx": s.blur_px,
            "offsetX": s.offset_x,
            "offsetY": s.offset_y,
        })),
        "placement": match style.placement {
            vicut_core::CaptionPlacement::Bottom => "bottom",
            vicut_core::CaptionPlacement::Top => "top",
        },
    })
}

fn caption_to_json(caption: &CaptionCue) -> serde_json::Value {
    serde_json::json!({
        "id": caption.id,
        "start": caption.start.as_ticks(),
        "end": caption.end.as_ticks(),
        "text": caption.text,
    })
}

fn marker_to_json(marker: &Marker) -> serde_json::Value {
    serde_json::json!({
        "id": marker.id,
        "time": marker.time.as_ticks(),
        "name": marker.name,
    })
}

fn background_to_json(bg: &Background) -> serde_json::Value {
    match bg {
        Background::Color(color) => serde_json::json!({ "kind": "color", "color": color }),
        Background::Gradient { from, to, angle } => serde_json::json!({
            "kind": "gradient",
            "from": from,
            "to": to,
            "angle": angle,
        }),
    }
}

fn transition_to_json(transition: &ClipTransition) -> serde_json::Value {
    serde_json::json!({
        "id": transition.id,
        "trackId": transition.track_id,
        "at": transition.at.as_ticks(),
        "duration": transition.duration.as_ticks(),
        "kind": match transition.kind {
            TransitionType::CrossDissolve => "crossDissolve",
            TransitionType::Fade => "fade",
            TransitionType::Wipe => "wipe",
            TransitionType::Slide => "slide",
            TransitionType::Zoom => "zoom",
            TransitionType::Blur => "blur",
        },
        "direction": transition.direction.map(|d| match d {
            TransitionDirection::Left => "left",
            TransitionDirection::Right => "right",
            TransitionDirection::Up => "up",
            TransitionDirection::Down => "down",
        }),
    })
}

fn compound_to_json(compound: &vicut_core::advanced::CompoundContent) -> serde_json::Value {
    serde_json::json!({
        "clips": compound.clips.iter().map(|c| serde_json::json!({
            "id": c.id,
            "name": c.name,
            "start": c.start.as_ticks(),
            "duration": c.duration.as_ticks(),
            "sourceIn": c.source_in.as_ticks(),
            "speed": c.speed,
            "volume": c.volume,
            "assetId": c.asset_id,
        })).collect::<Vec<_>>(),
    })
}

fn adjustment_to_json(adjustment: &vicut_core::advanced::AdjustmentContent) -> serde_json::Value {
    serde_json::json!({
        "effects": adjustment.effects.iter().map(effect_to_json).collect::<Vec<_>>(),
        "strength": adjustment.strength,
    })
}

fn tracking_to_json(tracking: &vicut_core::advanced::MotionTrack) -> serde_json::Value {
    serde_json::json!({
        "id": tracking.id,
        "name": tracking.name,
        "samples": tracking.samples.iter().map(|s| serde_json::json!({
            "time": s.time.as_ticks(),
            "x": s.x,
            "y": s.y,
        })).collect::<Vec<_>>(),
        "source": match tracking.source {
            vicut_core::TrackSource::Manual => "manual",
            vicut_core::TrackSource::Detector => "detector",
        },
    })
}

fn multicam_to_json(multicam: &vicut_core::advanced::MulticamContent) -> serde_json::Value {
    serde_json::json!({
        "angles": multicam.angles.iter().map(|a| serde_json::json!({
            "id": a.id,
            "name": a.name,
            "assetId": a.asset_id,
            "sourceIn": a.source_in.as_ticks(),
        })).collect::<Vec<_>>(),
        "activeAngleId": multicam.active_angle_id,
    })
}
