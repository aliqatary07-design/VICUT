//! Project I/O — load project JSON files compatible with web/desktop format.

use anyhow::{Context, Result};
use serde_json::{Map, Value};
use std::path::Path;
use vicut_core::advanced::{
    AdjustmentContent, CompoundChild, CompoundContent, MotionTrack, MulticamAngle, MulticamContent,
    TrackSample, TrackSource,
};
use vicut_core::effects::{
    BlendMode, CurveData, CurvePoint, Effect, EffectMask, EffectParams, EffectType, LutData,
    MaskKind, WheelsData,
};
use vicut_core::motion::{AnimProp, Easing, Keyframe};
use vicut_core::text::{
    CaptionPlacement, CaptionStyle, TextAlign, TextBackground, TextPosition, TextShadow,
    TextStroke, TextStyle,
};
use vicut_core::{
    Background, CaptionCue, Clip, ClipTimeMap, ClipTransform, ClipTransition, FrameRate, Marker,
    MediaTime, Project, SceneTracks, Track, TrackKind, TransitionDirection, TransitionType,
};

/// Load a project and fail if it does not validate. Used by commands that
/// need a usable document (inspect/edl/render-plan/export).
pub fn load_project(path: &Path) -> Result<LoadedProject> {
    let loaded = load_project_raw(path)?;
    let errors = loaded.project.validate_all();
    if !errors.is_empty() {
        anyhow::bail!(
            "project validation failed: {}",
            errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    Ok(loaded)
}

/// Load a project without validating it, so `validate` can report the
/// problems instead of bailing before it ever sees the document.
pub fn load_project_raw(path: &Path) -> Result<LoadedProject> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read project file: {}", path.display()))?;

    let root: Value = serde_json::from_str(&text)
        .with_context(|| format!("invalid JSON in project file: {}", path.display()))?;

    let root_obj = root
        .as_object()
        .context("project file must be a JSON object")?;

    // Detect envelope format: { version, project } or bare project
    let (doc, _version) = if root_obj.contains_key("project") {
        let version = root_obj
            .get("version")
            .and_then(|v| v.as_u64())
            .map(|v| v as u32)
            .unwrap_or(1);
        let doc = root_obj
            .get("project")
            .and_then(|v| v.as_object())
            .context("project envelope must contain a 'project' object")?;
        (doc, version)
    } else {
        // Bare project document
        (root_obj, 0)
    };

    parse_project(doc)
}

#[derive(Debug)]
pub struct LoadedProject {
    pub project: Project,
    // Extras could be preserved for round-trip but not needed for headless
}

fn parse_project(doc: &Map<String, Value>) -> Result<LoadedProject> {
    let id = get_string(doc, "id")?;
    let name = get_string(doc, "name")?;
    let width = get_u32(doc, "width")?;
    let height = get_u32(doc, "height")?;
    let fps = parse_frame_rate(doc.get("fps"))?;

    let tracks_value = doc
        .get("tracks")
        .and_then(|v| v.as_object())
        .context("missing tracks object")?;

    let overlay = parse_track_list(tracks_value, "overlay", TrackKind::Overlay)?;
    let audio = parse_track_list(tracks_value, "audio", TrackKind::Audio)?;
    let main = parse_main_track(tracks_value)?;

    let captions = parse_captions(doc.get("captions"))?;
    let caption_style = parse_caption_style(doc.get("captionStyle"))?;
    let markers = parse_markers(doc.get("markers"))?;
    let background = parse_background(doc.get("background"))?;
    let transitions = parse_transitions(doc.get("transitions"))?;

    let project = Project {
        id,
        name,
        width,
        height,
        fps,
        tracks: SceneTracks {
            overlay,
            main,
            audio,
        },
        captions,
        caption_style,
        markers,
        background,
        transitions,
    };

    // No validation here: `load_project` validates, `load_project_raw`
    // deliberately does not (see `commands::validate`).
    Ok(LoadedProject { project })
}

/// Parse the `fps` field: canonical `{ numerator, denominator }` object
/// (web/desktop format), a bare positive integer, or a `"num/den"` / preset
/// string. Mirrors the desktop `project_file.rs` parser.
fn parse_frame_rate(value: Option<&Value>) -> Result<FrameRate> {
    let value = value.context("missing required field: fps")?;
    match value {
        Value::Object(obj) => {
            let numerator = get_u32(obj, "numerator")?;
            let denominator = get_u32(obj, "denominator")?;
            if numerator == 0 || denominator == 0 {
                anyhow::bail!("fps must be {{ numerator, denominator }} positive integers");
            }
            Ok(FrameRate::new(numerator, denominator))
        }
        Value::Number(n) => {
            let fps = n
                .as_u64()
                .filter(|v| *v > 0)
                .context("fps must be a positive integer")?;
            Ok(FrameRate::new(
                u32::try_from(fps).context("fps out of range")?,
                1,
            ))
        }
        Value::String(s) => {
            if let Some((num, den)) = s.split_once('/') {
                let numerator: u32 = num.trim().parse().context("invalid fps numerator")?;
                let denominator: u32 = den.trim().parse().context("invalid fps denominator")?;
                if numerator == 0 || denominator == 0 {
                    anyhow::bail!("fps must be positive");
                }
                return Ok(FrameRate::new(numerator, denominator));
            }
            match s.trim().to_lowercase().as_str() {
                "24" => Ok(FrameRate::fps24()),
                "25" => Ok(FrameRate::fps25()),
                "30" => Ok(FrameRate::fps30()),
                "60" => Ok(FrameRate::fps60()),
                "23.976" | "23976" => Ok(FrameRate::fps23_976()),
                "29.97" | "2997" => Ok(FrameRate::fps29_97()),
                other => {
                    let fps: u32 = other.parse().context("invalid fps")?;
                    if fps == 0 {
                        anyhow::bail!("fps must be positive");
                    }
                    Ok(FrameRate::new(fps, 1))
                }
            }
        }
        _ => anyhow::bail!("fps must be an object, number, or string"),
    }
}

fn parse_main_track(tracks: &Map<String, Value>) -> Result<Track> {
    let main_value = tracks
        .get("main")
        .and_then(|v| v.as_object())
        .context("project must have a main track")?;

    let id = get_string(main_value, "id")?;
    let name = get_string(main_value, "name")?;

    let empty: &[Value] = &[];
    let clips_value: &[Value] = main_value
        .get("clips")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(empty);

    let mut clips = Vec::with_capacity(clips_value.len());
    for clip_value in clips_value {
        clips.push(parse_clip(clip_value, &id)?);
    }

    let mut track = Track::new(id, TrackKind::Main, name);
    track.muted = get_bool(main_value, "muted").unwrap_or(false);
    track.locked = get_bool(main_value, "locked").unwrap_or(false);
    track.visible = get_bool(main_value, "visible").unwrap_or(true);
    track.solo = get_bool(main_value, "solo").unwrap_or(false);
    track.clips = clips;

    Ok(track)
}

fn parse_track_list(tracks: &Map<String, Value>, key: &str, kind: TrackKind) -> Result<Vec<Track>> {
    let items = match tracks.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => anyhow::bail!("tracks.{key} must be an array"),
    };

    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .with_context(|| format!("tracks.{key}[{index}] must be an object"))?;
        let id = get_string(obj, "id")?;
        let name = get_string(obj, "name")?;

        let empty: &[Value] = &[];
        let clips_value: &[Value] = obj
            .get("clips")
            .and_then(|v| v.as_array())
            .map(|a| a.as_slice())
            .unwrap_or(empty);

        let mut clips = Vec::with_capacity(clips_value.len());
        for clip_value in clips_value {
            clips.push(parse_clip(clip_value, &id)?);
        }

        let mut track = Track::new(id.clone(), kind, name);
        track.muted = get_bool(obj, "muted").unwrap_or(false);
        track.locked = get_bool(obj, "locked").unwrap_or(false);
        track.visible = get_bool(obj, "visible").unwrap_or(true);
        track.solo = get_bool(obj, "solo").unwrap_or(false);
        track.clips = clips;

        out.push(track);
    }
    Ok(out)
}

fn parse_clip(value: &Value, host_track_id: &str) -> Result<Clip> {
    let obj = value.as_object().context("clip must be an object")?;

    let id = get_string(obj, "id")?;
    let name = get_string(obj, "name")?;
    let start = MediaTime::from_ticks(get_i64(obj, "start")?);
    let duration = MediaTime::from_ticks(get_i64(obj, "duration")?);
    let source_in = MediaTime::from_ticks(get_i64_opt(obj, "sourceIn").unwrap_or(0));
    let speed = get_f32_opt(obj, "speed").unwrap_or(1.0);
    let volume = get_f32_opt(obj, "volume").unwrap_or(1.0);
    let fade_in = MediaTime::from_ticks(get_i64_opt(obj, "fadeInTicks").unwrap_or(0));
    let fade_out = MediaTime::from_ticks(get_i64_opt(obj, "fadeOutTicks").unwrap_or(0));
    let asset_id = get_string_opt(obj, "assetId").filter(|s| !s.is_empty());

    let track_id = get_string_opt(obj, "trackId").unwrap_or_else(|| host_track_id.to_string());

    let keyframes = parse_keyframes(obj.get("keyframes"))?;
    let effects = parse_effects(obj.get("effects"))?;
    let transform = parse_transform(obj.get("transform"))?;
    let time_map = parse_time_map(obj.get("timeMap"))?;
    let text = parse_text_style(obj.get("text"))?;
    let compound = parse_compound(obj.get("compound"))?;
    let adjustment = parse_adjustment(obj.get("adjustment"))?;
    let tracking = parse_tracking(obj.get("tracking"))?;
    let multicam = parse_multicam(obj.get("multicam"))?;

    Ok(Clip {
        id,
        track_id,
        name,
        start,
        duration,
        source_in,
        speed,
        volume,
        fade_in,
        fade_out,
        asset_id,
        keyframes,
        effects,
        transform,
        time_map,
        text,
        compound,
        adjustment,
        tracking,
        multicam,
        link_group_id: get_string_opt(obj, "linkGroup").filter(|s| !s.is_empty()),
        color_label: get_string_opt(obj, "colorLabel").filter(|s| !s.is_empty()),
    })
}

fn parse_keyframes(value: Option<&Value>) -> Result<Vec<Keyframe>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }

    let map = value.as_object().context("keyframes must be an object")?;
    let mut out = Vec::new();

    for (prop_name, keys_value) in map {
        let prop = match prop_name.as_str() {
            "opacity" => AnimProp::Opacity,
            "scale" => AnimProp::Scale,
            "scaleX" => AnimProp::ScaleX,
            "scaleY" => AnimProp::ScaleY,
            "x" => AnimProp::X,
            "y" => AnimProp::Y,
            "rotation" => AnimProp::Rotation,
            "anchorX" => AnimProp::AnchorX,
            "anchorY" => AnimProp::AnchorY,
            _ => anyhow::bail!("unknown animatable prop: {prop_name}"),
        };

        let keys = keys_value.as_array().context("keyframes array expected")?;
        for key_value in keys {
            let key_obj = key_value
                .as_object()
                .context("keyframe must be an object")?;
            let id = get_string(key_obj, "id")?;
            let time = MediaTime::from_ticks(get_i64(key_obj, "time")?);
            let value = get_f32(key_obj, "value")?;
            let easing = parse_easing(key_obj)?;
            out.push(Keyframe {
                id,
                prop,
                time,
                value,
                easing,
            });
        }
    }
    Ok(out)
}

fn parse_easing(obj: &Map<String, Value>) -> Result<Easing> {
    let easing_name = get_string(obj, "easing")?;
    match easing_name.as_str() {
        "linear" => Ok(Easing::Linear),
        "easeIn" => Ok(Easing::EaseIn),
        "easeOut" => Ok(Easing::EaseOut),
        "easeInOut" => Ok(Easing::EaseInOut),
        "step" => Ok(Easing::Step),
        "easeInCubic" => Ok(Easing::EaseInCubic),
        "easeOutCubic" => Ok(Easing::EaseOutCubic),
        "easeInOutCubic" => Ok(Easing::EaseInOutCubic),
        "smooth" => Ok(Easing::Smooth),
        "bezier" => {
            let handles = obj
                .get("handles")
                .and_then(|v| v.as_object())
                .context("bezier easing needs handles")?;
            let x1 = get_f32(handles, "x1")?;
            let y1 = get_f32(handles, "y1")?;
            let x2 = get_f32(handles, "x2")?;
            let y2 = get_f32(handles, "y2")?;
            Ok(Easing::Bezier { x1, y1, x2, y2 })
        }
        _ => anyhow::bail!("unknown easing: {easing_name}"),
    }
}

fn parse_effects(value: Option<&Value>) -> Result<Vec<Effect>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }

    let items = value.as_array().context("effects must be an array")?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(parse_effect(item)?);
    }
    Ok(out)
}

fn parse_effect(value: &Value) -> Result<Effect> {
    let obj = value.as_object().context("effect must be an object")?;
    let id = get_string(obj, "id")?;
    let type_name = get_string(obj, "type")?;
    let effect_type = match type_name.as_str() {
        "blur" => EffectType::Blur,
        "brightness" => EffectType::Brightness,
        "contrast" => EffectType::Contrast,
        "grayscale" => EffectType::Grayscale,
        "saturate" => EffectType::Saturate,
        "sharpen" => EffectType::Sharpen,
        "exposure" => EffectType::Exposure,
        "temperature" => EffectType::Temperature,
        "tint" => EffectType::Tint,
        "vignette" => EffectType::Vignette,
        "grain" => EffectType::Grain,
        "chroma" => EffectType::Chroma,
        "hsl" => EffectType::Hsl,
        "curves" => EffectType::Curves,
        "wheels" => EffectType::Wheels,
        "lut" => EffectType::Lut,
        "highlights" => EffectType::Highlights,
        "shadows" => EffectType::Shadows,
        "whites" => EffectType::Whites,
        "blacks" => EffectType::Blacks,
        "vibrance" => EffectType::Vibrance,
        _ => anyhow::bail!("unknown effect type: {type_name}"),
    };
    let amount = get_f32(obj, "amount")?;
    let opacity = get_f32_opt(obj, "opacity");
    // Malformed mask/params are a parse error, never silently dropped:
    // discarding them would hide a corrupt file behind a plausible render.
    let mask = match obj.get("mask") {
        Some(v) if !matches!(v, Value::Null) => {
            Some(parse_effect_mask(v).with_context(|| format!("effect {id}: malformed mask"))?)
        }
        _ => None,
    };
    let params = match obj.get("params") {
        Some(v) if !matches!(v, Value::Null) => {
            Some(parse_effect_params(v).with_context(|| format!("effect {id}: malformed params"))?)
        }
        _ => None,
    };

    Ok(Effect {
        id,
        effect_type,
        amount,
        opacity,
        mask,
        params,
    })
}

fn parse_effect_mask(value: &Value) -> Result<EffectMask> {
    let obj = value.as_object().context("mask must be an object")?;
    let kind = match get_string(obj, "kind")?.as_str() {
        "rect" => MaskKind::Rect,
        "ellipse" => MaskKind::Ellipse,
        _ => anyhow::bail!("mask kind must be rect|ellipse"),
    };
    Ok(EffectMask {
        kind,
        x: get_f32(obj, "x")?,
        y: get_f32(obj, "y")?,
        w: get_f32(obj, "w")?,
        h: get_f32(obj, "h")?,
        feather: get_f32(obj, "feather")?,
        invert: get_bool(obj, "invert").unwrap_or(false),
        rotation: get_f32(obj, "rotation").unwrap_or(0.0),
    })
}

fn parse_effect_params(value: &Value) -> Result<EffectParams> {
    let obj = value.as_object().context("params must be an object")?;
    let mut params = EffectParams::default();

    params.color = get_string_opt(obj, "color");
    params.smooth = get_f32_opt(obj, "smooth");
    params.saturation = get_f32_opt(obj, "saturation");
    params.lightness = get_f32_opt(obj, "lightness");
    params.lut_preset = get_string_opt(obj, "lutPreset");

    if let Some(lut) = obj.get("lut") {
        let lut_obj = lut.as_object().context("lut must be an object")?;
        let size = get_i64(lut_obj, "size")?;
        let table_value = lut_obj
            .get("table")
            .and_then(|v| v.as_array())
            .context("lut table must be an array")?;
        let mut table = Vec::with_capacity(table_value.len());
        for item in table_value {
            table.push(item.as_f64().context("lut table must hold numbers")? as f32);
        }
        let title = get_string_opt(lut_obj, "title");
        params.lut = Some(LutData {
            size: size.max(0) as u32,
            table,
            title,
        });
    }

    if let Some(curve) = obj.get("curve") {
        let curve_obj = curve.as_object().context("curve must be an object")?;
        let mut curve_data = CurveData::default();
        for channel in ["master", "r", "g", "b"] {
            if let Some(points) = curve_obj.get(channel).and_then(|v| v.as_array()) {
                let mut channel_points = Vec::with_capacity(points.len());
                for point in points {
                    let p_obj = point.as_object().context("curve point must be an object")?;
                    channel_points.push(CurvePoint {
                        x: get_f32(p_obj, "x")?,
                        y: get_f32(p_obj, "y")?,
                    });
                }
                match channel {
                    "master" => curve_data.master = channel_points,
                    "r" => curve_data.r = channel_points,
                    "g" => curve_data.g = channel_points,
                    "b" => curve_data.b = channel_points,
                    _ => {}
                }
            }
        }
        params.curve = Some(curve_data);
    }

    if let Some(wheels) = obj.get("wheels") {
        let wheels_obj = wheels.as_object().context("wheels must be an object")?;
        let lift = parse_wheel_triple(wheels_obj, "lift")?;
        let gamma = parse_wheel_triple(wheels_obj, "gamma")?;
        let gain = parse_wheel_triple(wheels_obj, "gain")?;
        params.wheels = Some(WheelsData { lift, gamma, gain });
    }

    Ok(params)
}

fn parse_wheel_triple(obj: &Map<String, Value>, key: &str) -> Result<[f32; 3]> {
    let arr = obj
        .get(key)
        .and_then(|v| v.as_array())
        .context(format!("wheels.{key} must be a 3-tuple"))?;
    if arr.len() != 3 {
        anyhow::bail!("wheels.{key} must be a 3-tuple");
    }
    Ok([
        arr[0].as_f64().context("wheels value must be number")? as f32,
        arr[1].as_f64().context("wheels value must be number")? as f32,
        arr[2].as_f64().context("wheels value must be number")? as f32,
    ])
}

fn parse_transform(value: Option<&Value>) -> Result<ClipTransform> {
    let Some(value) = value else {
        return Ok(ClipTransform::default());
    };
    if matches!(value, Value::Null) {
        return Ok(ClipTransform::default());
    }

    let obj = value.as_object().context("transform must be an object")?;
    let mut transform = ClipTransform::default();

    transform.x = get_f32_opt(obj, "x");
    transform.y = get_f32_opt(obj, "y");
    transform.scale = get_f32_opt(obj, "scale");
    transform.scale_x = get_f32_opt(obj, "scaleX");
    transform.scale_y = get_f32_opt(obj, "scaleY");
    transform.rotation = get_f32_opt(obj, "rotation");
    transform.anchor_x = get_f32_opt(obj, "anchorX");
    transform.anchor_y = get_f32_opt(obj, "anchorY");
    transform.opacity = get_f32_opt(obj, "opacity");
    transform.crop_left = get_f32_opt(obj, "cropLeft");
    transform.crop_top = get_f32_opt(obj, "cropTop");
    transform.crop_right = get_f32_opt(obj, "cropRight");
    transform.crop_bottom = get_f32_opt(obj, "cropBottom");
    transform.flip_h = get_bool(obj, "flipH").unwrap_or(false);
    transform.flip_v = get_bool(obj, "flipV").unwrap_or(false);

    if let Some(blend_str) = get_string_opt(obj, "blend") {
        transform.blend = match blend_str.as_str() {
            "normal" => BlendMode::Normal,
            "multiply" => BlendMode::Multiply,
            "screen" => BlendMode::Screen,
            "overlay" => BlendMode::Overlay,
            "darken" => BlendMode::Darken,
            "lighten" => BlendMode::Lighten,
            "difference" => BlendMode::Difference,
            _ => BlendMode::Normal,
        };
    }

    Ok(transform)
}

fn parse_time_map(value: Option<&Value>) -> Result<ClipTimeMap> {
    let Some(value) = value else {
        return Ok(ClipTimeMap::default());
    };
    if matches!(value, Value::Null) {
        return Ok(ClipTimeMap::default());
    }

    let obj = value.as_object().context("timeMap must be an object")?;
    let mut map = ClipTimeMap {
        reverse: get_bool(obj, "reverse").unwrap_or(false),
        freeze: get_bool(obj, "freeze").unwrap_or(false),
        freeze_offset: get_i64_opt(obj, "freezeOffset").map(MediaTime::from_ticks),
        speed_keys: Vec::new(),
        remap_keys: Vec::new(),
    };

    if let Some(keys) = obj.get("speedKeys").and_then(|v| v.as_array()) {
        for item in keys {
            let key_obj = item.as_object().context("speedKey must be an object")?;
            map.speed_keys.push(vicut_core::motion::SpeedKey {
                id: get_string(key_obj, "id")?,
                time: MediaTime::from_ticks(get_i64(key_obj, "time")?),
                speed: get_f32(key_obj, "speed")?,
            });
        }
    }

    if let Some(keys) = obj.get("remapKeys").and_then(|v| v.as_array()) {
        for item in keys {
            let key_obj = item.as_object().context("remapKey must be an object")?;
            map.remap_keys.push(vicut_core::motion::RemapKey {
                id: get_string(key_obj, "id")?,
                time: MediaTime::from_ticks(get_i64(key_obj, "time")?),
                source: MediaTime::from_ticks(get_i64(key_obj, "source")?),
            });
        }
    }

    Ok(map)
}

fn parse_text_style(value: Option<&Value>) -> Result<Option<TextStyle>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }

    let obj = value.as_object().context("text must be an object")?;
    let align = match get_string(obj, "align")?.as_str() {
        "left" => TextAlign::Left,
        "center" => TextAlign::Center,
        "right" => TextAlign::Right,
        _ => anyhow::bail!("unknown text align"),
    };

    let position_obj = obj
        .get("position")
        .and_then(|v| v.as_object())
        .context("text position is required")?;
    let position = TextPosition {
        x: get_f32(position_obj, "x")?,
        y: get_f32(position_obj, "y")?,
    };

    let anchor = match obj.get("anchor").and_then(|v| v.as_object()) {
        Some(a) => Some(TextPosition {
            x: get_f32(a, "x")?,
            y: get_f32(a, "y")?,
        }),
        None => None,
    };

    let stroke = match obj.get("stroke").and_then(|v| v.as_object()) {
        Some(s) => Some(TextStroke {
            color: get_string(s, "color")?,
            width_px: get_f32(s, "widthPx")?,
        }),
        None => None,
    };

    let shadow = match obj.get("shadow").and_then(|v| v.as_object()) {
        Some(s) => Some(TextShadow {
            color: get_string(s, "color")?,
            blur_px: get_f32(s, "blurPx")?,
            offset_x: get_f32(s, "offsetX")?,
            offset_y: get_f32(s, "offsetY")?,
        }),
        None => None,
    };

    let background = match obj.get("background").and_then(|v| v.as_object()) {
        Some(b) => Some(TextBackground {
            color: get_string(b, "color")?,
            padding_px: get_f32_opt(b, "paddingPx"),
            radius_px: get_f32_opt(b, "radiusPx"),
        }),
        None => None,
    };

    Ok(Some(TextStyle {
        text: get_string(obj, "text")?,
        font_family: get_string(obj, "fontFamily")?,
        font_size_px: get_f32(obj, "fontSizePx")?,
        font_weight: get_i64(obj, "fontWeight")? as u16,
        align,
        color: get_string(obj, "color")?,
        stroke,
        shadow,
        background,
        position,
        anchor,
        max_width_frac: get_f32_opt(obj, "maxWidthFrac"),
        line_height: get_f32_opt(obj, "lineHeight"),
    }))
}

fn parse_caption_style(value: Option<&Value>) -> Result<Option<CaptionStyle>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }

    let obj = value
        .as_object()
        .context("captionStyle must be an object")?;
    let align = match get_string(obj, "align")?.as_str() {
        "left" => TextAlign::Left,
        "center" => TextAlign::Center,
        "right" => TextAlign::Right,
        _ => anyhow::bail!("unknown caption align"),
    };

    let placement = match obj.get("placement").and_then(|v| v.as_str()) {
        Some("top") => CaptionPlacement::Top,
        _ => CaptionPlacement::Bottom,
    };

    let stroke = match obj.get("stroke").and_then(|v| v.as_object()) {
        Some(s) => Some(TextStroke {
            color: get_string(s, "color")?,
            width_px: get_f32(s, "widthPx")?,
        }),
        None => None,
    };

    let shadow = match obj.get("shadow").and_then(|v| v.as_object()) {
        Some(s) => Some(TextShadow {
            color: get_string(s, "color")?,
            blur_px: get_f32(s, "blurPx")?,
            offset_x: get_f32(s, "offsetX")?,
            offset_y: get_f32(s, "offsetY")?,
        }),
        None => None,
    };

    Ok(Some(CaptionStyle {
        font_family: get_string(obj, "fontFamily")?,
        font_size_px: get_f32(obj, "fontSizePx")?,
        font_weight: get_i64(obj, "fontWeight")? as u16,
        align,
        color: get_string(obj, "color")?,
        background_color: get_string(obj, "backgroundColor")?,
        background_opacity: get_f32(obj, "backgroundOpacity")?,
        stroke,
        shadow,
        placement,
    }))
}

fn parse_captions(value: Option<&Value>) -> Result<Vec<CaptionCue>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }

    let items = value.as_array().context("captions must be an array")?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object().context("caption must be an object")?;
        out.push(CaptionCue {
            id: get_string(obj, "id")?,
            start: MediaTime::from_ticks(get_i64(obj, "start")?),
            end: MediaTime::from_ticks(get_i64(obj, "end")?),
            text: get_string(obj, "text")?,
        });
    }
    Ok(out)
}

fn parse_markers(value: Option<&Value>) -> Result<Vec<Marker>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }

    let items = value.as_array().context("markers must be an array")?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object().context("marker must be an object")?;
        out.push(Marker {
            id: get_string(obj, "id")?,
            time: MediaTime::from_ticks(get_i64(obj, "time")?),
            name: get_string(obj, "name")?,
        });
    }
    Ok(out)
}

fn parse_background(value: Option<&Value>) -> Result<Option<Background>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }

    let obj = value.as_object().context("background must be an object")?;
    let kind = get_string(obj, "kind")?;

    match kind.as_str() {
        "color" => Ok(Some(Background::Color(get_string(obj, "color")?))),
        "gradient" => Ok(Some(Background::Gradient {
            from: get_string(obj, "from")?,
            to: get_string(obj, "to")?,
            angle: get_f32(obj, "angle")?,
        })),
        _ => anyhow::bail!("unknown background kind: {kind}"),
    }
}

fn parse_transitions(value: Option<&Value>) -> Result<Vec<ClipTransition>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }

    let items = value.as_array().context("transitions must be an array")?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object().context("transition must be an object")?;
        let kind = match get_string(obj, "kind")?.as_str() {
            "crossDissolve" => TransitionType::CrossDissolve,
            "fade" => TransitionType::Fade,
            "wipe" => TransitionType::Wipe,
            "slide" => TransitionType::Slide,
            "zoom" => TransitionType::Zoom,
            "blur" => TransitionType::Blur,
            _ => anyhow::bail!("unknown transition type"),
        };
        let direction = match obj.get("direction").and_then(|v| v.as_str()) {
            None => None,
            Some("left") => Some(TransitionDirection::Left),
            Some("right") => Some(TransitionDirection::Right),
            Some("up") => Some(TransitionDirection::Up),
            Some("down") => Some(TransitionDirection::Down),
            Some(other) => anyhow::bail!("unknown transition direction: {other}"),
        };

        out.push(ClipTransition {
            id: get_string(obj, "id")?,
            track_id: get_string(obj, "trackId")?,
            at: MediaTime::from_ticks(get_i64(obj, "at")?),
            duration: MediaTime::from_ticks(get_i64(obj, "duration")?),
            kind,
            direction,
        });
    }
    Ok(out)
}

fn parse_compound(value: Option<&Value>) -> Result<Option<CompoundContent>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }

    let obj = value.as_object().context("compound must be an object")?;
    let clips_value = obj
        .get("clips")
        .and_then(|v| v.as_array())
        .context("compound.clips must be an array")?;

    let mut clips = Vec::with_capacity(clips_value.len());
    for item in clips_value {
        let child_obj = item
            .as_object()
            .context("compound child must be an object")?;
        clips.push(CompoundChild {
            id: get_string(child_obj, "id")?,
            name: get_string(child_obj, "name")?,
            start: MediaTime::from_ticks(get_i64(child_obj, "start")?),
            duration: MediaTime::from_ticks(get_i64(child_obj, "duration")?),
            source_in: MediaTime::from_ticks(get_i64_opt(child_obj, "sourceIn").unwrap_or(0)),
            speed: get_f32_opt(child_obj, "speed").unwrap_or(1.0),
            volume: get_f32_opt(child_obj, "volume").unwrap_or(1.0),
            asset_id: get_string_opt(child_obj, "assetId").filter(|s| !s.is_empty()),
        });
    }

    Ok(Some(CompoundContent { clips }))
}

fn parse_adjustment(value: Option<&Value>) -> Result<Option<AdjustmentContent>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }

    let obj = value.as_object().context("adjustment must be an object")?;
    let effects = parse_effects(obj.get("effects"))?;
    let strength = get_f32_opt(obj, "strength");

    Ok(Some(AdjustmentContent { effects, strength }))
}

fn parse_tracking(value: Option<&Value>) -> Result<Option<MotionTrack>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }

    let obj = value.as_object().context("tracking must be an object")?;
    let samples_value = obj
        .get("samples")
        .and_then(|v| v.as_array())
        .context("tracking.samples must be an array")?;

    let mut samples = Vec::with_capacity(samples_value.len());
    for item in samples_value {
        let s_obj = item
            .as_object()
            .context("tracking sample must be an object")?;
        samples.push(TrackSample {
            time: MediaTime::from_ticks(get_i64(s_obj, "time")?),
            x: get_f32(s_obj, "x")?,
            y: get_f32(s_obj, "y")?,
        });
    }

    let source = match obj.get("source").and_then(|v| v.as_str()) {
        Some("manual") => TrackSource::Manual,
        // "auto" accepted for compatibility with older files.
        Some("detector" | "auto") => TrackSource::Detector,
        None => TrackSource::Manual,
        Some(other) => anyhow::bail!("unknown tracking source: {other}"),
    };

    Ok(Some(MotionTrack {
        id: get_string(obj, "id")?,
        name: get_string(obj, "name")?,
        samples,
        source,
    }))
}

fn parse_multicam(value: Option<&Value>) -> Result<Option<MulticamContent>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }

    let obj = value.as_object().context("multicam must be an object")?;
    let angles_value = obj
        .get("angles")
        .and_then(|v| v.as_array())
        .context("multicam.angles must be an array")?;

    let mut angles = Vec::with_capacity(angles_value.len());
    for item in angles_value {
        let angle_obj = item
            .as_object()
            .context("multicam angle must be an object")?;
        angles.push(MulticamAngle {
            id: get_string(angle_obj, "id")?,
            name: get_string(angle_obj, "name")?,
            asset_id: get_string_opt(angle_obj, "assetId").filter(|s| !s.is_empty()),
            source_in: MediaTime::from_ticks(get_i64_opt(angle_obj, "sourceIn").unwrap_or(0)),
        });
    }

    let active_angle_id = get_string(obj, "activeAngleId")?;

    Ok(Some(MulticamContent {
        angles,
        active_angle_id,
    }))
}

// --- JSON helpers ---

fn get_string(obj: &Map<String, Value>, key: &str) -> Result<String> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .with_context(|| format!("missing or invalid field: {key}"))
}

fn get_string_opt(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}

fn get_i64(obj: &Map<String, Value>, key: &str) -> Result<i64> {
    obj.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)))
        .with_context(|| format!("missing or invalid field: {key}"))
}

fn get_i64_opt(obj: &Map<String, Value>, key: &str) -> Option<i64> {
    obj.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|u| u as i64)))
}

fn get_u32(obj: &Map<String, Value>, key: &str) -> Result<u32> {
    get_i64(obj, key)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("{key} out of range"))
}

fn get_f32(obj: &Map<String, Value>, key: &str) -> Result<f32> {
    obj.get(key)
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .with_context(|| format!("missing or invalid field: {key}"))
}

fn get_f32_opt(obj: &Map<String, Value>, key: &str) -> Option<f32> {
    obj.get(key).and_then(|v| v.as_f64()).map(|v| v as f32)
}

fn get_bool(obj: &Map<String, Value>, key: &str) -> Result<bool> {
    obj.get(key)
        .and_then(|v| v.as_bool())
        .with_context(|| format!("missing or invalid field: {key}"))
}
