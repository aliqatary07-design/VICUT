//! Canonical `.vicut` project file I/O.
//!
//! This is the single source of truth for the on-disk project document shared
//! by the desktop app and the headless CLI:
//!
//! - [`load_json`] parses envelope v0 (bare) through v4 into [`Project`]
//!   documents, applying the same additive migration the web client uses
//!   (missing `updatedAt`, track flags, and clip optionals gain defaults;
//!   values are never rewritten), then validates the document.
//! - [`parse_json`] is the same parse without the version gate or the final
//!   validation, for callers that report problems themselves (`vicut validate`).
//! - [`save_json`] writes a v4 `{ version, project }` envelope with the same
//!   camelCase field names, so web/desktop/CLI output interchanges.
//! - [`DocExtras`] is the lossless sidecar: payloads the Rust core has no
//!   fields for (`ducking`, `audioFx`, compound-child render extras, and any
//!   unknown future keys) are stashed per id on load and merged back on save.
//!   Nothing is ever silently dropped.
//!
//! Media-bin records (`desktopAssets`) are desktop-specific and live in
//! `apps/desktop`; this module only knows the project document itself.
//!
//! Anything the document cannot represent is a loud [`ProjectFileError`],
//! never a silent substitution.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value};

use crate::advanced::{
    AdjustmentContent, CompoundChild, CompoundContent, MotionTrack, MulticamAngle, MulticamContent,
    TrackSample, TrackSource,
};
use crate::captions::CaptionCue;
use crate::effects::{
    BlendMode, CurveData, CurvePoint, Effect, EffectMask, EffectParams, EffectType, LutData,
    MaskKind, WheelsData,
};
use crate::motion::{AnimProp, ClipTimeMap, ClipTransform, Easing, Keyframe, RemapKey, SpeedKey};
use crate::project::{Background, Clip, Marker, Project, SceneTracks, Track, TrackKind};
use crate::text::{
    CaptionPlacement, CaptionStyle, TextAlign, TextBackground, TextPosition, TextShadow,
    TextStroke, TextStyle,
};
use crate::time::{FrameRate, MediaTime};
use crate::transitions::{ClipTransition, TransitionDirection, TransitionType};

/// On-disk schema written by [`save_json`].
///
/// Must stay in sync with `CURRENT_PROJECT_JSON_VERSION` in
/// `apps/web/src/lib/editor/project.ts` (see `scripts/verify-desktop26.mjs`).
pub const PROJECT_JSON_VERSION: u32 = 4;
/// Oldest envelope this client migrates forward (bare docs are version 0).
pub const MIN_SUPPORTED_PROJECT_JSON_VERSION: u32 = 1;

/// Payloads preserved opaquely across load/save, keyed by id.
///
/// The Rust core is the source of truth for everything it models; this map
/// only carries what the core has no fields for, so a web → desktop → web
/// round-trip is lossless.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocExtras {
    /// Unknown top-level `project` keys (never `version`/`project` itself).
    pub project_extra: Map<String, Value>,
    /// Per-track stashed keys (e.g. `ducking`) + unknown track fields.
    pub track_extra: HashMap<String, Map<String, Value>>,
    /// Per-clip stashed keys (e.g. `audioFx`) + unknown clip fields.
    pub clip_extra: HashMap<String, Map<String, Value>>,
    /// Per compound-child stashed keys (child `keyframes`/`effects`/`text`/
    /// fades have no Rust-core fields) + unknown child fields.
    pub compound_child_extra: HashMap<String, Map<String, Value>>,
}

impl DocExtras {
    /// Duplicate a clip's sidecar (split: both halves inherit `audioFx`).
    pub fn fork_clip(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        if let Some(extra) = self.clip_extra.get(from).cloned() {
            self.clip_extra.insert(to.to_string(), extra);
        }
    }

    /// Drop a clip's sidecar (delete/consume).
    pub fn drop_clip(&mut self, id: &str) {
        self.clip_extra.remove(id);
    }

    /// Drop a track's sidecar (lane removal).
    pub fn drop_track(&mut self, id: &str) {
        self.track_extra.remove(id);
    }
}

/// A parsed project file: the editable core document plus its sidecar.
#[derive(Clone, Debug)]
pub struct LoadedProject {
    pub project: Project,
    pub extras: DocExtras,
}

/// Why a project file was rejected.
#[derive(Clone, Debug, PartialEq)]
pub enum ProjectFileError {
    /// Invalid JSON syntax.
    Parse(String),
    /// Well-formed JSON with an unsupported envelope version.
    UnsupportedVersion(u32),
    /// Well-formed JSON that fails document validation/conversion.
    Invalid(String),
}

impl std::fmt::Display for ProjectFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(message) => write!(f, "invalid project JSON: {message}"),
            Self::UnsupportedVersion(version) => write!(
                f,
                "unsupported project version {version} (newest supported: {PROJECT_JSON_VERSION})"
            ),
            Self::Invalid(message) => write!(f, "invalid project document: {message}"),
        }
    }
}

impl std::error::Error for ProjectFileError {}

// ---------------------------------------------------------------------------
// JSON access helpers (all errors carry a dotted path)
// ---------------------------------------------------------------------------

fn invalid(path: &str, message: impl Into<String>) -> ProjectFileError {
    ProjectFileError::Invalid(format!("{}: {}", path, message.into()))
}

fn as_object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>, ProjectFileError> {
    value
        .as_object()
        .ok_or_else(|| invalid(path, "expected an object"))
}

fn req_str(map: &Map<String, Value>, key: &str, path: &str) -> Result<String, ProjectFileError> {
    match map.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(invalid(path, format!("{key} must be a string"))),
        None => Err(invalid(path, format!("missing required field {key}"))),
    }
}

fn opt_str(
    map: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<String>, ProjectFileError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(invalid(path, format!("{key} must be a string"))),
    }
}

fn req_i64(map: &Map<String, Value>, key: &str, path: &str) -> Result<i64, ProjectFileError> {
    match map.get(key) {
        Some(Value::Number(n)) if n.is_i64() => Ok(n.as_i64().unwrap_or_default()),
        Some(Value::Number(n)) if n.is_u64() => {
            let v = n.as_u64().unwrap_or_default();
            i64::try_from(v).map_err(|_| invalid(path, format!("{key} is out of range")))
        }
        Some(_) => Err(invalid(path, format!("{key} must be an integer"))),
        None => Err(invalid(path, format!("missing required field {key}"))),
    }
}

fn opt_i64(
    map: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<i64>, ProjectFileError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) if n.is_i64() => Ok(Some(n.as_i64().unwrap_or_default())),
        Some(Value::Number(n)) if n.is_u64() => {
            let v = n.as_u64().unwrap_or_default();
            i64::try_from(v)
                .map(Some)
                .map_err(|_| invalid(path, format!("{key} is out of range")))
        }
        Some(_) => Err(invalid(path, format!("{key} must be an integer"))),
    }
}

fn opt_f32(
    map: &Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<f32>, ProjectFileError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .map(|v| Some(v as f32))
            .ok_or_else(|| invalid(path, format!("{key} must be a number"))),
        Some(_) => Err(invalid(path, format!("{key} must be a number"))),
    }
}

fn req_f32(map: &Map<String, Value>, key: &str, path: &str) -> Result<f32, ProjectFileError> {
    opt_f32(map, key, path)?.ok_or_else(|| invalid(path, format!("missing required field {key}")))
}

fn opt_bool(
    map: &Map<String, Value>,
    key: &str,
    path: &str,
    default: bool,
) -> Result<bool, ProjectFileError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(invalid(path, format!("{key} must be a boolean"))),
    }
}

fn opt_array<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<Option<&'a Vec<Value>>, ProjectFileError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => Ok(Some(items)),
        Some(_) => Err(invalid(path, format!("{key} must be an array"))),
    }
}

fn req_array<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    path: &str,
) -> Result<&'a Vec<Value>, ProjectFileError> {
    opt_array(map, key, path)?.ok_or_else(|| invalid(path, format!("missing required field {key}")))
}

// ---------------------------------------------------------------------------
// Envelope + migration
// ---------------------------------------------------------------------------

/// Current UTC time as an ISO-8601 `YYYY-MM-DDTHH:MM:SS.mmmZ` string.
///
/// The web requires `updatedAt` to parse as a date; clients regenerate it on
/// every save (same as the web store, which stamps on each commit).
pub fn now_iso_utc() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
        .max(0);
    let secs = millis.div_euclid(1000);
    let ms = millis.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let time = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z",
        time / 3600,
        (time / 60) % 60,
        time % 60
    )
}

/// Howard Hinnant's days-to-civil conversion (proleptic Gregorian).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    year += i64::from(month <= 2);
    (year, month, day)
}

/// Split a raw JSON value into `(version, project document)`.
///
/// A bare document (no `{ version, project }` wrapper) is version 0. Envelope
/// versions are not range-checked here; [`load_value`] does that.
fn split_envelope(root: &Value) -> Result<(u32, &Map<String, Value>), ProjectFileError> {
    let root_obj = as_object(root, "project file")?;

    // Detect the envelope version: a bare doc (no wrapper) is version 0.
    let (version, doc_value) = if root_obj.contains_key("project")
        && (root_obj.contains_key("version")
            || root_obj.get("project").is_some_and(|p| p.is_object()))
    {
        match root_obj.get("version") {
            Some(Value::Number(n)) => {
                let version = n.as_u64().ok_or_else(|| {
                    ProjectFileError::Invalid("project version must be an integer".to_string())
                })?;
                let version = u32::try_from(version).map_err(|_| {
                    ProjectFileError::Invalid("project version is out of range".to_string())
                })?;
                let doc = root_obj.get("project").ok_or_else(|| {
                    ProjectFileError::Invalid("project payload must be an object".to_string())
                })?;
                (version, doc)
            }
            // `{ project }` without a version reads as v1 (pre-envelope writers).
            _ if root_obj.contains_key("project") && !root_obj.contains_key("version") => {
                let doc = &root_obj["project"];
                (1, doc)
            }
            _ => {
                // No `project` wrapper and no bare-doc shape: fall through to
                // the bare-doc check below for a precise error.
                (0, root)
            }
        }
    } else {
        (0, root)
    };

    // A bare doc must at least look like a project (id + tracks).
    if version == 0 {
        let bare = as_object(doc_value, "project")?;
        if !bare.contains_key("id") || !bare.contains_key("tracks") {
            return Err(ProjectFileError::Invalid(
                "project JSON must be { version, project } or a bare project".to_string(),
            ));
        }
    }

    Ok((version, as_object(doc_value, "project")?))
}

/// The project document object inside a raw `.vicut` JSON value
/// (`{ version, project }` envelope or a bare project document).
///
/// Envelope versions are not range-checked here, matching [`parse_value`].
pub fn project_document(root: &Value) -> Result<&Map<String, Value>, ProjectFileError> {
    split_envelope(root).map(|(_, doc)| doc)
}

fn ensure_supported_version(version: u32) -> Result<(), ProjectFileError> {
    if version > PROJECT_JSON_VERSION {
        return Err(ProjectFileError::UnsupportedVersion(version));
    }
    if version != 0 && version < MIN_SUPPORTED_PROJECT_JSON_VERSION {
        return Err(ProjectFileError::UnsupportedVersion(version));
    }
    Ok(())
}

/// Parse a project file without the version gate or final validation.
///
/// Used by callers that need to report validation problems themselves
/// (`vicut validate`). Additive migration still applies.
pub fn parse_json(text: &str) -> Result<LoadedProject, ProjectFileError> {
    let root: Value =
        serde_json::from_str(text).map_err(|e| ProjectFileError::Parse(e.to_string()))?;
    parse_value(&root)
}

/// Like [`parse_json`], over an already-parsed JSON value.
pub fn parse_value(root: &Value) -> Result<LoadedProject, ProjectFileError> {
    let (_, doc) = split_envelope(root)?;
    parse_project_doc(doc, "project")
}

/// Parse and validate a project file: envelope v0 (bare) through v4.
///
/// Values are migrated additively exactly like the web's `migrateProjectDoc`
/// (missing `updatedAt`/flags/optionals gain defaults); invalid values fail
/// loudly via [`Project::validate_all`].
pub fn load_json(text: &str) -> Result<LoadedProject, ProjectFileError> {
    let root: Value =
        serde_json::from_str(text).map_err(|e| ProjectFileError::Parse(e.to_string()))?;
    load_value(&root)
}

/// Like [`load_json`], over an already-parsed JSON value.
pub fn load_value(root: &Value) -> Result<LoadedProject, ProjectFileError> {
    let (version, doc) = split_envelope(root)?;
    ensure_supported_version(version)?;
    let loaded = parse_project_doc(doc, "project")?;
    let problems = loaded.project.validate_all();
    if !problems.is_empty() {
        return Err(ProjectFileError::Invalid(format!(
            "{} problem(s); first: {}",
            problems.len(),
            problems[0]
        )));
    }
    Ok(loaded)
}

/// Serialize a document to a v4 `{ version, project }` envelope.
///
/// Unknown/extra fields from [`DocExtras`] merge back under their original
/// keys (core-managed keys always win), so web → desktop → web round-trips
/// are lossless. `updatedAt` is stamped fresh, like the web store.
pub fn save_json(project: &Project, extras: &DocExtras) -> String {
    let envelope = save_json_value(project, extras);
    serde_json::to_string_pretty(&envelope)
        .unwrap_or_else(|_| "{\"version\":4,\"project\":{}}".to_string())
}

/// Like [`save_json`] but returns the envelope as a [`Value`], so callers can
/// add sidecar records (the desktop media bin) before printing.
pub fn save_json_value(project: &Project, extras: &DocExtras) -> Value {
    let mut doc = project_to_json(project);

    // Merge stashed unknown top-level fields (core keys win).
    if let Value::Object(doc_obj) = &mut doc {
        for (key, value) in &extras.project_extra {
            doc_obj.entry(key.clone()).or_insert_with(|| value.clone());
        }
        doc_obj.insert("updatedAt".to_string(), Value::String(now_iso_utc()));
    }

    // Re-attach per-track / per-clip sidecars.
    if let Value::Object(doc_obj) = &mut doc {
        attach_track_extras(doc_obj, extras);
        attach_clip_extras(doc_obj, extras);
    }

    serde_json::json!({
        "version": PROJECT_JSON_VERSION,
        "project": doc,
    })
}

fn attach_track_extras(doc_obj: &mut Map<String, Value>, extras: &DocExtras) {
    let Some(tracks) = doc_obj.get_mut("tracks").and_then(Value::as_object_mut) else {
        return;
    };
    let visit = |track: &mut Value| {
        let Some(obj) = track.as_object_mut() else {
            return;
        };
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(extra) = extras.track_extra.get(&id) {
            for (key, value) in extra {
                obj.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    };
    if let Some(Value::Array(overlay)) = tracks.get_mut("overlay") {
        for track in overlay {
            visit(track);
        }
    }
    if let Some(main) = tracks.get_mut("main") {
        visit(main);
    }
    if let Some(Value::Array(audio)) = tracks.get_mut("audio") {
        for track in audio {
            visit(track);
        }
    }
}

fn attach_clip_extras(doc_obj: &mut Map<String, Value>, extras: &DocExtras) {
    let Some(tracks) = doc_obj.get_mut("tracks").and_then(Value::as_object_mut) else {
        return;
    };
    let visit_track = |track: &mut Value| {
        let Some(clips) = track.get_mut("clips").and_then(Value::as_array_mut) else {
            return;
        };
        for clip in clips.iter_mut() {
            let Some(obj) = clip.as_object_mut() else {
                continue;
            };
            let id = obj
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(extra) = extras.clip_extra.get(&id) {
                for (key, value) in extra {
                    obj.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
            // Compound children extras merge back under their child ids.
            if let Some(compound) = obj.get_mut("compound").and_then(Value::as_object_mut)
                && let Some(Value::Array(children)) = compound.get_mut("clips")
            {
                for child in children.iter_mut() {
                    let Some(child_obj) = child.as_object_mut() else {
                        continue;
                    };
                    let child_id = child_obj
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(extra) = extras.compound_child_extra.get(&child_id) {
                        for (key, value) in extra {
                            child_obj
                                .entry(key.clone())
                                .or_insert_with(|| value.clone());
                        }
                    }
                }
            }
        }
    };
    if let Some(Value::Array(overlay)) = tracks.get_mut("overlay") {
        for track in overlay {
            visit_track(track);
        }
    }
    if let Some(main) = tracks.get_mut("main") {
        visit_track(main);
    }
    if let Some(Value::Array(audio)) = tracks.get_mut("audio") {
        for track in audio {
            visit_track(track);
        }
    }
}

// ---------------------------------------------------------------------------
// Document conversion (web JSON -> vicut-core)
// ---------------------------------------------------------------------------

fn parse_project_doc(
    doc: &Map<String, Value>,
    path: &str,
) -> Result<LoadedProject, ProjectFileError> {
    let id = req_str(doc, "id", path)?;
    let name = req_str(doc, "name", path)?;
    if id.trim().is_empty() {
        return Err(invalid(path, "project id must be a non-empty string"));
    }
    if name.trim().is_empty() {
        return Err(invalid(path, "project name must not be empty"));
    }
    let width = req_i64(doc, "width", path)?;
    let height = req_i64(doc, "height", path)?;
    if width <= 0 || height <= 0 || width > 16384 || height > 16384 {
        return Err(invalid(
            path,
            "canvas width/height must be integers 1..16384",
        ));
    }
    let fps = parse_frame_rate(doc.get("fps"), &format!("{path}.fps"))?;

    let tracks_value = doc
        .get("tracks")
        .ok_or_else(|| invalid(path, "missing required field tracks"))?;
    let tracks_obj = as_object(tracks_value, &format!("{path}.tracks"))?;

    let mut extras = DocExtras::default();
    for (key, value) in doc {
        match key.as_str() {
            "id" | "name" | "width" | "height" | "fps" | "tracks" | "updatedAt" | "captions"
            | "captionStyle" | "markers" | "background" | "transitions" => {}
            _ => {
                extras.project_extra.insert(key.clone(), value.clone());
            }
        }
    }

    let overlay = parse_track_list(tracks_obj, "overlay", TrackKind::Overlay, &mut extras, path)?;
    let audio = parse_track_list(tracks_obj, "audio", TrackKind::Audio, &mut extras, path)?;
    let main_value = tracks_obj
        .get("main")
        .ok_or_else(|| invalid(path, "project must have a main track"))?;
    as_object(main_value, &format!("{path}.tracks.main"))?;
    let mut main_tracks = parse_track_list_inner(
        std::slice::from_ref(main_value),
        TrackKind::Main,
        &mut extras,
        path,
        "main",
    )?;
    if main_tracks.len() != 1 {
        return Err(invalid(path, "project must have a main track"));
    }
    let main = main_tracks
        .pop()
        .unwrap_or_else(|| Track::new("main", TrackKind::Main, "Main"));

    let captions = parse_captions(doc.get("captions"), path)?;
    let caption_style = parse_caption_style(doc.get("captionStyle"), path)?;
    let markers = parse_markers(doc.get("markers"), path)?;
    let background = parse_background(doc.get("background"), path)?;
    let transitions = parse_transitions(doc.get("transitions"), path)?;

    let project = Project {
        id,
        name,
        width: width as u32,
        height: height as u32,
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

    Ok(LoadedProject { project, extras })
}

/// Parse `fps`: the canonical `{ numerator, denominator }` object, or (CLI
/// compatibility) a bare positive integer or a `"num/den"` / preset string.
fn parse_frame_rate(value: Option<&Value>, path: &str) -> Result<FrameRate, ProjectFileError> {
    let Some(value) = value else {
        return Err(invalid(path, "missing required field fps"));
    };
    match value {
        Value::Object(obj) => {
            let numerator = req_i64(obj, "numerator", path)?;
            let denominator = req_i64(obj, "denominator", path)?;
            if numerator <= 0
                || denominator <= 0
                || numerator > 1_000_000
                || denominator > 1_000_000
            {
                return Err(invalid(
                    path,
                    "fps must be { numerator, denominator } positive integers",
                ));
            }
            Ok(FrameRate::new(numerator as u32, denominator as u32))
        }
        Value::Number(n) => {
            let fps = n
                .as_u64()
                .filter(|v| *v > 0)
                .ok_or_else(|| invalid(path, "fps must be a positive integer"))?;
            let fps = u32::try_from(fps).map_err(|_| invalid(path, "fps out of range"))?;
            Ok(FrameRate::new(fps, 1))
        }
        Value::String(s) => {
            if let Some((num, den)) = s.split_once('/') {
                let numerator: u32 = num
                    .trim()
                    .parse()
                    .map_err(|_| invalid(path, "invalid fps numerator"))?;
                let denominator: u32 = den
                    .trim()
                    .parse()
                    .map_err(|_| invalid(path, "invalid fps denominator"))?;
                if numerator == 0 || denominator == 0 {
                    return Err(invalid(path, "fps must be positive"));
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
                    let fps: u32 = other.parse().map_err(|_| invalid(path, "invalid fps"))?;
                    if fps == 0 {
                        return Err(invalid(path, "fps must be positive"));
                    }
                    Ok(FrameRate::new(fps, 1))
                }
            }
        }
        _ => Err(invalid(path, "fps must be an object, number, or string")),
    }
}

fn parse_track_list(
    tracks: &Map<String, Value>,
    key: &str,
    kind: TrackKind,
    extras: &mut DocExtras,
    path: &str,
) -> Result<Vec<Track>, ProjectFileError> {
    // v0/v1 docs may omit the lane containers; they read as empty.
    let items = match tracks.get(key) {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err(invalid(path, format!("tracks.{key} must be an array"))),
    };
    parse_track_list_inner(items, kind, extras, path, key)
}

fn parse_track_list_inner(
    items: &[Value],
    kind: TrackKind,
    extras: &mut DocExtras,
    path: &str,
    key: &str,
) -> Result<Vec<Track>, ProjectFileError> {
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{path}.tracks.{key}[{index}]");
        let obj = as_object(item, &item_path)?;
        let id = req_str(obj, "id", &item_path)?;
        let name = req_str(obj, "name", &item_path)?;
        let track_kind = match obj.get("kind").and_then(Value::as_str) {
            Some("overlay") => TrackKind::Overlay,
            Some("main") => TrackKind::Main,
            Some("audio") => TrackKind::Audio,
            Some(_) => return Err(invalid(&item_path, "track kind must be overlay|main|audio")),
            // v0 docs may omit the kind; the container decides.
            None => kind,
        };
        let clips_value = obj.get("clips");
        let clips_items = match clips_value {
            None | Some(Value::Null) => &[][..],
            Some(Value::Array(items)) => &items[..],
            Some(_) => return Err(invalid(&item_path, "track clips must be an array")),
        };
        let mut clips = Vec::with_capacity(clips_items.len());
        for (clip_index, clip_value) in clips_items.iter().enumerate() {
            let clip_path = format!("{item_path}.clips[{clip_index}]");
            clips.push(parse_clip(clip_value, &id, &clip_path, extras)?);
        }
        let mut track = Track::new(id.clone(), track_kind, name);
        track.muted = opt_bool(obj, "muted", &item_path, false)?;
        track.locked = opt_bool(obj, "locked", &item_path, false)?;
        track.visible = opt_bool(obj, "visible", &item_path, true)?;
        track.solo = opt_bool(obj, "solo", &item_path, false)?;
        track.clips = clips;

        // Stash web-only lane payloads (ducking) + unknown keys per track id.
        let mut extra = Map::new();
        for (k, v) in obj {
            match k.as_str() {
                "id" | "kind" | "name" | "clips" | "muted" | "locked" | "visible" | "solo" => {}
                _ => {
                    extra.insert(k.clone(), v.clone());
                }
            }
        }
        if !extra.is_empty() {
            extras.track_extra.insert(id, extra);
        }
        out.push(track);
    }
    Ok(out)
}

#[allow(clippy::too_many_lines)]
fn parse_clip(
    value: &Value,
    host_track_id: &str,
    path: &str,
    extras: &mut DocExtras,
) -> Result<Clip, ProjectFileError> {
    let obj = as_object(value, path)?;
    let id = req_str(obj, "id", path)?;
    let name = req_str(obj, "name", path)?;
    let start = req_i64(obj, "start", path)?;
    let duration = req_i64(obj, "duration", path)?;
    let source_in = opt_i64(obj, "sourceIn", path)?.unwrap_or(0);
    let speed = opt_f32(obj, "speed", path)?.unwrap_or(1.0);
    let volume = opt_f32(obj, "volume", path)?.unwrap_or(1.0);
    let fade_in = opt_i64(obj, "fadeInTicks", path)?.unwrap_or(0);
    let fade_out = opt_i64(obj, "fadeOutTicks", path)?.unwrap_or(0);
    let asset_id = opt_str(obj, "assetId", path)?.filter(|s| !s.is_empty());
    let link_group_id = opt_str(obj, "linkGroup", path)?.filter(|s| !s.is_empty());
    let color_label = opt_str(obj, "colorLabel", path)?.filter(|s| !s.is_empty());

    let track_id = match obj.get("trackId").and_then(Value::as_str) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => host_track_id.to_string(),
    };

    let keyframes = parse_keyframes(obj.get("keyframes"), path)?;
    let effects = parse_effects(obj.get("effects"), path)?;
    let transform = parse_transform(obj.get("transform"), path)?;
    let time_map = parse_time_map(obj.get("timeMap"), path)?;
    let text = parse_text_style(obj.get("text"), path)?;
    let compound = parse_compound(obj.get("compound"), path, extras)?;
    let adjustment = parse_adjustment(obj.get("adjustment"), path)?;
    let tracking = parse_tracking(obj.get("tracking"), path)?;
    let multicam = parse_multicam(obj.get("multicam"), path)?;

    // Stash web-only clip payloads (audioFx) + unknown keys per clip id.
    let mut extra = Map::new();
    for (k, v) in obj {
        match k.as_str() {
            "id" | "trackId" | "name" | "start" | "duration" | "sourceIn" | "speed" | "volume"
            | "fadeInTicks" | "fadeOutTicks" | "assetId" | "keyframes" | "effects"
            | "transform" | "timeMap" | "text" | "compound" | "adjustment" | "tracking"
            | "multicam" | "linkGroup" | "colorLabel" => {}
            _ => {
                extra.insert(k.clone(), v.clone());
            }
        }
    }
    if !extra.is_empty() {
        extras.clip_extra.insert(id.clone(), extra);
    }

    Ok(Clip {
        id,
        track_id,
        name,
        start: MediaTime::from_ticks(start),
        duration: MediaTime::from_ticks(duration),
        source_in: MediaTime::from_ticks(source_in),
        speed,
        volume,
        fade_in: MediaTime::from_ticks(fade_in),
        fade_out: MediaTime::from_ticks(fade_out),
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
        link_group_id,
        color_label,
    })
}

// --- keyframes ---

fn anim_prop_from_str(s: &str) -> Option<AnimProp> {
    match s {
        "opacity" => Some(AnimProp::Opacity),
        "scale" => Some(AnimProp::Scale),
        "scaleX" => Some(AnimProp::ScaleX),
        "scaleY" => Some(AnimProp::ScaleY),
        "x" => Some(AnimProp::X),
        "y" => Some(AnimProp::Y),
        "rotation" => Some(AnimProp::Rotation),
        "anchorX" => Some(AnimProp::AnchorX),
        "anchorY" => Some(AnimProp::AnchorY),
        _ => None,
    }
}

fn anim_prop_to_str(prop: AnimProp) -> &'static str {
    match prop {
        AnimProp::Opacity => "opacity",
        AnimProp::Scale => "scale",
        AnimProp::ScaleX => "scaleX",
        AnimProp::ScaleY => "scaleY",
        AnimProp::X => "x",
        AnimProp::Y => "y",
        AnimProp::Rotation => "rotation",
        AnimProp::AnchorX => "anchorX",
        AnimProp::AnchorY => "anchorY",
    }
}

fn easing_from_str(s: &str) -> Option<Easing> {
    match s {
        "linear" => Some(Easing::Linear),
        "easeIn" => Some(Easing::EaseIn),
        "easeOut" => Some(Easing::EaseOut),
        "easeInOut" => Some(Easing::EaseInOut),
        "step" => Some(Easing::Step),
        "easeInCubic" => Some(Easing::EaseInCubic),
        "easeOutCubic" => Some(Easing::EaseOutCubic),
        "easeInOutCubic" => Some(Easing::EaseInOutCubic),
        "smooth" => Some(Easing::Smooth),
        "bezier" => Some(Easing::Bezier {
            x1: 0.0,
            y1: 0.0,
            x2: 1.0,
            y2: 1.0,
        }),
        _ => None,
    }
}

fn easing_to_str(easing: &Easing) -> &'static str {
    match easing {
        Easing::Linear => "linear",
        Easing::EaseIn => "easeIn",
        Easing::EaseOut => "easeOut",
        Easing::EaseInOut => "easeInOut",
        Easing::Step => "step",
        Easing::EaseInCubic => "easeInCubic",
        Easing::EaseOutCubic => "easeOutCubic",
        Easing::EaseInOutCubic => "easeInOutCubic",
        Easing::Smooth => "smooth",
        Easing::Bezier { .. } => "bezier",
    }
}

fn parse_keyframes(value: Option<&Value>, path: &str) -> Result<Vec<Keyframe>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }
    let map = as_object(value, &format!("{path}.keyframes"))?;
    let mut out = Vec::new();
    for (prop_name, keys_value) in map {
        let prop = anim_prop_from_str(prop_name)
            .ok_or_else(|| invalid(path, format!("unknown animatable prop: {prop_name}")))?;
        let keys = keys_value
            .as_array()
            .ok_or_else(|| invalid(path, format!("keyframes for {prop_name} must be an array")))?;
        for (index, key_value) in keys.iter().enumerate() {
            let key_path = format!("{path}.keyframes.{prop_name}[{index}]");
            let key_obj = as_object(key_value, &key_path)?;
            let id = req_str(key_obj, "id", &key_path)?;
            let time = req_i64(key_obj, "time", &key_path)?;
            let easing_name = req_str(key_obj, "easing", &key_path)?;
            let mut easing = easing_from_str(&easing_name)
                .ok_or_else(|| invalid(&key_path, format!("unknown easing: {easing_name}")))?;
            // `bezier` carries its handles on the key; every other easing
            // must omit them (same rule as the web validator).
            if easing_name == "bezier" {
                let handles_value = key_obj
                    .get("handles")
                    .ok_or_else(|| invalid(&key_path, "bezier easing needs handles".to_string()))?;
                let handles = as_object(handles_value, &format!("{key_path}.handles"))?;
                let num = |k: &str| {
                    handles
                        .get(k)
                        .and_then(Value::as_f64)
                        .map(|v| v as f32)
                        .ok_or_else(|| {
                            invalid(&key_path, format!("bezier handle {k} must be finite"))
                        })
                };
                easing = Easing::Bezier {
                    x1: num("x1")?,
                    y1: num("y1")?,
                    x2: num("x2")?,
                    y2: num("y2")?,
                };
            } else if key_obj.contains_key("handles") {
                return Err(invalid(
                    &key_path,
                    format!("handles are only valid with bezier easing (got {easing_name})"),
                ));
            }
            out.push(Keyframe {
                id,
                prop,
                time: MediaTime::from_ticks(time),
                value: req_f32(key_obj, "value", &key_path)?,
                easing,
            });
        }
    }
    Ok(out)
}

// --- effects ---

fn effect_type_from_str(s: &str) -> Option<EffectType> {
    match s {
        "blur" => Some(EffectType::Blur),
        "brightness" => Some(EffectType::Brightness),
        "contrast" => Some(EffectType::Contrast),
        "grayscale" => Some(EffectType::Grayscale),
        "saturate" => Some(EffectType::Saturate),
        "sharpen" => Some(EffectType::Sharpen),
        "exposure" => Some(EffectType::Exposure),
        "temperature" => Some(EffectType::Temperature),
        "tint" => Some(EffectType::Tint),
        "vignette" => Some(EffectType::Vignette),
        "grain" => Some(EffectType::Grain),
        "chroma" => Some(EffectType::Chroma),
        "hsl" => Some(EffectType::Hsl),
        "curves" => Some(EffectType::Curves),
        "wheels" => Some(EffectType::Wheels),
        "lut" => Some(EffectType::Lut),
        "highlights" => Some(EffectType::Highlights),
        "shadows" => Some(EffectType::Shadows),
        "whites" => Some(EffectType::Whites),
        "blacks" => Some(EffectType::Blacks),
        "vibrance" => Some(EffectType::Vibrance),
        _ => None,
    }
}

fn effect_type_to_str(t: EffectType) -> &'static str {
    match t {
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

fn parse_effects(value: Option<&Value>, path: &str) -> Result<Vec<Effect>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| invalid(path, "clip effects must be an array"))?;
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{path}.effects[{index}]");
        out.push(parse_effect(item, &item_path)?);
    }
    Ok(out)
}

fn parse_effect(value: &Value, path: &str) -> Result<Effect, ProjectFileError> {
    let obj = as_object(value, path)?;
    let id = req_str(obj, "id", path)?;
    let type_name = req_str(obj, "type", path)?;
    let effect_type = effect_type_from_str(&type_name)
        .ok_or_else(|| invalid(path, format!("unknown effect type: {type_name}")))?;
    let amount = req_f32(obj, "amount", path)?;
    let opacity = opt_f32(obj, "opacity", path)?;
    let mask = match obj.get("mask") {
        None | Some(Value::Null) => None,
        Some(mask_value) => Some(parse_effect_mask(mask_value, &format!("{path}.mask"))?),
    };
    let params = match obj.get("params") {
        None | Some(Value::Null) => None,
        Some(params_value) => Some(parse_effect_params(
            params_value,
            &format!("{path}.params"),
        )?),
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

fn parse_effect_mask(value: &Value, path: &str) -> Result<EffectMask, ProjectFileError> {
    let obj = as_object(value, path)?;
    let kind = match obj.get("kind").and_then(Value::as_str) {
        Some("rect") => MaskKind::Rect,
        Some("ellipse") => MaskKind::Ellipse,
        _ => return Err(invalid(path, "mask kind must be rect|ellipse")),
    };
    Ok(EffectMask {
        kind,
        x: req_f32(obj, "x", path)?,
        y: req_f32(obj, "y", path)?,
        w: req_f32(obj, "w", path)?,
        h: req_f32(obj, "h", path)?,
        feather: req_f32(obj, "feather", path)?,
        invert: opt_bool(obj, "invert", path, false)?,
        rotation: opt_f32(obj, "rotation", path)?.unwrap_or(0.0),
    })
}

fn parse_curve_points(value: &Value, path: &str) -> Result<Vec<CurvePoint>, ProjectFileError> {
    let items = value
        .as_array()
        .ok_or_else(|| invalid(path, "curve points must be an array"))?;
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let item_path = format!("{path}[{i}]");
            let obj = as_object(item, &item_path)?;
            Ok(CurvePoint {
                x: req_f32(obj, "x", &item_path)?,
                y: req_f32(obj, "y", &item_path)?,
            })
        })
        .collect()
}

fn parse_effect_params(value: &Value, path: &str) -> Result<EffectParams, ProjectFileError> {
    let obj = as_object(value, path)?;
    let curve = match obj.get("curve") {
        None | Some(Value::Null) => None,
        Some(curve_value) => {
            let curve_obj = as_object(curve_value, &format!("{path}.curve"))?;
            let channel = |key: &str| {
                curve_obj
                    .get(key)
                    .map(|v| parse_curve_points(v, &format!("{path}.curve.{key}")))
                    .transpose()
                    .map(|v| v.unwrap_or_default())
            };
            Some(CurveData {
                master: channel("master")?,
                r: channel("r")?,
                g: channel("g")?,
                b: channel("b")?,
            })
        }
    };
    let wheels = match obj.get("wheels") {
        None | Some(Value::Null) => None,
        Some(wheels_value) => {
            let wheels_obj = as_object(wheels_value, &format!("{path}.wheels"))?;
            let triple = |key: &str| {
                let triple_path = format!("{path}.wheels.{key}");
                let arr = wheels_obj
                    .get(key)
                    .ok_or_else(|| invalid(&triple_path, "wheels channel must be a 3-tuple"))?;
                let items = arr
                    .as_array()
                    .ok_or_else(|| invalid(&triple_path, "wheels channel must be a 3-tuple"))?;
                if items.len() != 3 {
                    return Err(invalid(&triple_path, "wheels channel must be a 3-tuple"));
                }
                let mut out = [0.0f32; 3];
                for (i, item) in items.iter().enumerate() {
                    out[i] = item
                        .as_f64()
                        .ok_or_else(|| invalid(&triple_path, "wheels values must be numbers"))?
                        as f32;
                }
                Ok(out)
            };
            let opt_triple = |key: &str| {
                if wheels_obj.contains_key(key) {
                    triple(key).map(Some)
                } else {
                    Ok(None)
                }
            };
            // At least one channel is required; default to present-channel
            // triples so `{}` is rejected downstream by core validation.
            let lift = opt_triple("lift")?.unwrap_or([0.0, 0.0, 0.0]);
            let gamma = opt_triple("gamma")?.unwrap_or([1.0, 1.0, 1.0]);
            let gain = opt_triple("gain")?.unwrap_or([1.0, 1.0, 1.0]);
            Some(WheelsData { lift, gamma, gain })
        }
    };
    let lut = match obj.get("lut") {
        None | Some(Value::Null) => None,
        Some(lut_value) => {
            let lut_obj = as_object(lut_value, &format!("{path}.lut"))?;
            let size = req_i64(lut_obj, "size", path)?;
            let table_value = lut_obj
                .get("table")
                .ok_or_else(|| invalid(path, "lut table must be an array"))?;
            let table_items = table_value
                .as_array()
                .ok_or_else(|| invalid(path, "lut table must be an array"))?;
            let mut table = Vec::with_capacity(table_items.len());
            for item in table_items {
                table.push(
                    item.as_f64()
                        .ok_or_else(|| invalid(path, "lut table must hold numbers"))?
                        as f32,
                );
            }
            let title = opt_str(lut_obj, "title", path)?;
            Some(LutData {
                size: size.max(0) as u32,
                table,
                title,
            })
        }
    };
    Ok(EffectParams {
        color: opt_str(obj, "color", path)?,
        smooth: opt_f32(obj, "smooth", path)?,
        saturation: opt_f32(obj, "saturation", path)?,
        lightness: opt_f32(obj, "lightness", path)?,
        lut_preset: opt_str(obj, "lutPreset", path)?,
        lut,
        curve,
        wheels,
    })
}

// --- transform / time map ---

fn blend_from_str(s: &str) -> Option<BlendMode> {
    match s {
        "normal" => Some(BlendMode::Normal),
        "multiply" => Some(BlendMode::Multiply),
        "screen" => Some(BlendMode::Screen),
        "overlay" => Some(BlendMode::Overlay),
        "darken" => Some(BlendMode::Darken),
        "lighten" => Some(BlendMode::Lighten),
        "difference" => Some(BlendMode::Difference),
        _ => None,
    }
}

fn blend_to_str(blend: BlendMode) -> &'static str {
    match blend {
        BlendMode::Normal => "normal",
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::Difference => "difference",
    }
}

fn parse_transform(value: Option<&Value>, path: &str) -> Result<ClipTransform, ProjectFileError> {
    let Some(value) = value else {
        return Ok(ClipTransform::default());
    };
    if matches!(value, Value::Null) {
        return Ok(ClipTransform::default());
    }
    let obj = as_object(value, &format!("{path}.transform"))?;
    let tpath = format!("{path}.transform");
    let blend = match opt_str(obj, "blend", &tpath)? {
        None => BlendMode::Normal,
        Some(name) => blend_from_str(&name)
            .ok_or_else(|| invalid(&tpath, format!("unknown blend mode: {name}")))?,
    };
    Ok(ClipTransform {
        x: opt_f32(obj, "x", &tpath)?,
        y: opt_f32(obj, "y", &tpath)?,
        scale: opt_f32(obj, "scale", &tpath)?,
        scale_x: opt_f32(obj, "scaleX", &tpath)?,
        scale_y: opt_f32(obj, "scaleY", &tpath)?,
        rotation: opt_f32(obj, "rotation", &tpath)?,
        anchor_x: opt_f32(obj, "anchorX", &tpath)?,
        anchor_y: opt_f32(obj, "anchorY", &tpath)?,
        opacity: opt_f32(obj, "opacity", &tpath)?,
        crop_left: opt_f32(obj, "cropLeft", &tpath)?,
        crop_top: opt_f32(obj, "cropTop", &tpath)?,
        crop_right: opt_f32(obj, "cropRight", &tpath)?,
        crop_bottom: opt_f32(obj, "cropBottom", &tpath)?,
        flip_h: opt_bool(obj, "flipH", &tpath, false)?,
        flip_v: opt_bool(obj, "flipV", &tpath, false)?,
        blend,
        corner_radius_px: opt_f32(obj, "cornerRadius", &tpath)?,
        shadow_dx: opt_f32(obj, "shadowDx", &tpath)?,
        shadow_dy: opt_f32(obj, "shadowDy", &tpath)?,
        shadow_blur: opt_f32(obj, "shadowBlur", &tpath)?,
        shadow_opacity: opt_f32(obj, "shadowOpacity", &tpath)?,
        shadow_color: opt_str(obj, "shadowColor", &tpath)?,
    })
}

fn parse_time_map(value: Option<&Value>, path: &str) -> Result<ClipTimeMap, ProjectFileError> {
    let Some(value) = value else {
        return Ok(ClipTimeMap::default());
    };
    if matches!(value, Value::Null) {
        return Ok(ClipTimeMap::default());
    }
    let obj = as_object(value, &format!("{path}.timeMap"))?;
    let tpath = format!("{path}.timeMap");
    let mut map = ClipTimeMap {
        reverse: opt_bool(obj, "reverse", &tpath, false)?,
        freeze: opt_bool(obj, "freeze", &tpath, false)?,
        freeze_offset: opt_i64(obj, "freezeOffset", &tpath)?.map(MediaTime::from_ticks),
        speed_keys: Vec::new(),
        remap_keys: Vec::new(),
    };
    if let Some(keys) = opt_array(obj, "speedKeys", &tpath)? {
        for (i, item) in keys.iter().enumerate() {
            let item_path = format!("{tpath}.speedKeys[{i}]");
            let key_obj = as_object(item, &item_path)?;
            map.speed_keys.push(SpeedKey {
                id: req_str(key_obj, "id", &item_path)?,
                time: MediaTime::from_ticks(req_i64(key_obj, "time", &item_path)?),
                speed: req_f32(key_obj, "speed", &item_path)?,
            });
        }
    }
    if let Some(keys) = opt_array(obj, "remapKeys", &tpath)? {
        for (i, item) in keys.iter().enumerate() {
            let item_path = format!("{tpath}.remapKeys[{i}]");
            let key_obj = as_object(item, &item_path)?;
            map.remap_keys.push(RemapKey {
                id: req_str(key_obj, "id", &item_path)?,
                time: MediaTime::from_ticks(req_i64(key_obj, "time", &item_path)?),
                source: MediaTime::from_ticks(req_i64(key_obj, "source", &item_path)?),
            });
        }
    }
    Ok(map)
}

// --- text ---

fn text_align_from_str(s: &str) -> Option<TextAlign> {
    match s {
        "left" => Some(TextAlign::Left),
        "center" => Some(TextAlign::Center),
        "right" => Some(TextAlign::Right),
        _ => None,
    }
}

fn text_align_to_str(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

fn parse_text_style(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<TextStyle>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let obj = as_object(value, &format!("{path}.text"))?;
    let tpath = format!("{path}.text");
    let align_name = req_str(obj, "align", &tpath)?;
    let align = text_align_from_str(&align_name)
        .ok_or_else(|| invalid(&tpath, format!("unknown text align: {align_name}")))?;
    let position_value = obj
        .get("position")
        .ok_or_else(|| invalid(&tpath, "text position is required"))?;
    let position_obj = as_object(position_value, &format!("{tpath}.position"))?;
    let position = TextPosition {
        x: req_f32(position_obj, "x", &tpath)?,
        y: req_f32(position_obj, "y", &tpath)?,
    };
    let anchor = match obj.get("anchor") {
        None | Some(Value::Null) => None,
        Some(anchor_value) => {
            let anchor_obj = as_object(anchor_value, &format!("{tpath}.anchor"))?;
            Some(TextPosition {
                x: req_f32(anchor_obj, "x", &tpath)?,
                y: req_f32(anchor_obj, "y", &tpath)?,
            })
        }
    };
    let stroke = match obj.get("stroke") {
        None | Some(Value::Null) => None,
        Some(stroke_value) => {
            let stroke_obj = as_object(stroke_value, &format!("{tpath}.stroke"))?;
            Some(TextStroke {
                color: req_str(stroke_obj, "color", &tpath)?,
                width_px: req_f32(stroke_obj, "widthPx", &tpath)?,
            })
        }
    };
    let shadow = match obj.get("shadow") {
        None | Some(Value::Null) => None,
        Some(shadow_value) => {
            let shadow_obj = as_object(shadow_value, &format!("{tpath}.shadow"))?;
            Some(TextShadow {
                color: req_str(shadow_obj, "color", &tpath)?,
                blur_px: req_f32(shadow_obj, "blurPx", &tpath)?,
                offset_x: req_f32(shadow_obj, "offsetX", &tpath)?,
                offset_y: req_f32(shadow_obj, "offsetY", &tpath)?,
            })
        }
    };
    let background = match obj.get("background") {
        None | Some(Value::Null) => None,
        Some(bg_value) => {
            let bg_obj = as_object(bg_value, &format!("{tpath}.background"))?;
            Some(TextBackground {
                color: req_str(bg_obj, "color", &tpath)?,
                padding_px: opt_f32(bg_obj, "paddingPx", &tpath)?,
                radius_px: opt_f32(bg_obj, "radiusPx", &tpath)?,
            })
        }
    };
    let font_weight = req_i64(obj, "fontWeight", &tpath)?;
    Ok(Some(TextStyle {
        text: req_str(obj, "text", &tpath)?,
        font_family: req_str(obj, "fontFamily", &tpath)?,
        font_size_px: req_f32(obj, "fontSizePx", &tpath)?,
        font_weight: u16::try_from(font_weight.max(0)).unwrap_or(400),
        align,
        color: req_str(obj, "color", &tpath)?,
        stroke,
        shadow,
        background,
        position,
        anchor,
        max_width_frac: opt_f32(obj, "maxWidthFrac", &tpath)?,
        line_height: opt_f32(obj, "lineHeight", &tpath)?,
    }))
}

fn parse_caption_style(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<CaptionStyle>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let obj = as_object(value, &format!("{path}.captionStyle"))?;
    let cpath = format!("{path}.captionStyle");
    let align_name = req_str(obj, "align", &cpath)?;
    let align = text_align_from_str(&align_name)
        .ok_or_else(|| invalid(&cpath, format!("unknown caption align: {align_name}")))?;
    let placement = match obj.get("placement").and_then(Value::as_str) {
        Some("bottom") | None => CaptionPlacement::Bottom,
        Some("top") => CaptionPlacement::Top,
        Some(other) => {
            return Err(invalid(
                &cpath,
                format!("unknown caption placement: {other}"),
            ));
        }
    };
    let stroke = match obj.get("stroke") {
        None | Some(Value::Null) => None,
        Some(stroke_value) => {
            let stroke_obj = as_object(stroke_value, &format!("{cpath}.stroke"))?;
            Some(TextStroke {
                color: req_str(stroke_obj, "color", &cpath)?,
                width_px: req_f32(stroke_obj, "widthPx", &cpath)?,
            })
        }
    };
    let shadow = match obj.get("shadow") {
        None | Some(Value::Null) => None,
        Some(shadow_value) => {
            let shadow_obj = as_object(shadow_value, &format!("{cpath}.shadow"))?;
            Some(TextShadow {
                color: req_str(shadow_obj, "color", &cpath)?,
                blur_px: req_f32(shadow_obj, "blurPx", &cpath)?,
                offset_x: req_f32(shadow_obj, "offsetX", &cpath)?,
                offset_y: req_f32(shadow_obj, "offsetY", &cpath)?,
            })
        }
    };
    let font_weight = req_i64(obj, "fontWeight", &cpath)?;
    Ok(Some(CaptionStyle {
        font_family: req_str(obj, "fontFamily", &cpath)?,
        font_size_px: req_f32(obj, "fontSizePx", &cpath)?,
        font_weight: u16::try_from(font_weight.max(0)).unwrap_or(500),
        align,
        color: req_str(obj, "color", &cpath)?,
        background_color: req_str(obj, "backgroundColor", &cpath)?,
        background_opacity: req_f32(obj, "backgroundOpacity", &cpath)?,
        stroke,
        shadow,
        placement,
    }))
}

// --- advanced clip kinds ---

fn parse_compound(
    value: Option<&Value>,
    path: &str,
    extras: &mut DocExtras,
) -> Result<Option<CompoundContent>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let obj = as_object(value, &format!("{path}.compound"))?;
    let cpath = format!("{path}.compound");
    let items = req_array(obj, "clips", &cpath)?;
    let mut clips = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{cpath}.clips[{index}]");
        let child_obj = as_object(item, &item_path)?;
        let id = req_str(child_obj, "id", &item_path)?;
        clips.push(CompoundChild {
            id: id.clone(),
            name: req_str(child_obj, "name", &item_path)?,
            start: MediaTime::from_ticks(req_i64(child_obj, "start", &item_path)?),
            duration: MediaTime::from_ticks(req_i64(child_obj, "duration", &item_path)?),
            source_in: MediaTime::from_ticks(
                opt_i64(child_obj, "sourceIn", &item_path)?.unwrap_or(0),
            ),
            speed: opt_f32(child_obj, "speed", &item_path)?.unwrap_or(1.0),
            volume: opt_f32(child_obj, "volume", &item_path)?.unwrap_or(1.0),
            asset_id: opt_str(child_obj, "assetId", &item_path)?.filter(|s| !s.is_empty()),
        });
        // The core child is picture-only; stash render extras for the
        // round-trip (keyframes/effects/text/fades + unknown keys).
        let mut extra = Map::new();
        for (k, v) in child_obj {
            match k.as_str() {
                "id" | "name" | "start" | "duration" | "sourceIn" | "speed" | "volume"
                | "assetId" => {}
                _ => {
                    extra.insert(k.clone(), v.clone());
                }
            }
        }
        if !extra.is_empty() {
            extras.compound_child_extra.insert(id, extra);
        }
    }
    Ok(Some(CompoundContent { clips }))
}

fn parse_adjustment(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<AdjustmentContent>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let obj = as_object(value, &format!("{path}.adjustment"))?;
    let apath = format!("{path}.adjustment");
    let items = req_array(obj, "effects", &apath)?;
    let mut effects = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        effects.push(parse_effect(item, &format!("{apath}.effects[{index}]"))?);
    }
    let strength = opt_f32(obj, "strength", &apath)?;
    Ok(Some(AdjustmentContent { effects, strength }))
}

fn parse_tracking(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<MotionTrack>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let obj = as_object(value, &format!("{path}.tracking"))?;
    let tpath = format!("{path}.tracking");
    let items = req_array(obj, "samples", &tpath)?;
    let mut samples = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{tpath}.samples[{index}]");
        let sample_obj = as_object(item, &item_path)?;
        samples.push(TrackSample {
            time: MediaTime::from_ticks(req_i64(sample_obj, "time", &item_path)?),
            x: req_f32(sample_obj, "x", &item_path)?,
            y: req_f32(sample_obj, "y", &item_path)?,
        });
    }
    let source = match obj.get("source").and_then(Value::as_str) {
        // "auto" is accepted for compatibility with older CLI-written files.
        Some("detector" | "auto") => TrackSource::Detector,
        _ => TrackSource::Manual,
    };
    Ok(Some(MotionTrack {
        id: req_str(obj, "id", &tpath)?,
        name: req_str(obj, "name", &tpath)?,
        samples,
        source,
    }))
}

fn parse_multicam(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<MulticamContent>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let obj = as_object(value, &format!("{path}.multicam"))?;
    let mpath = format!("{path}.multicam");
    let items = req_array(obj, "angles", &mpath)?;
    let mut angles = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{mpath}.angles[{index}]");
        let angle_obj = as_object(item, &item_path)?;
        angles.push(MulticamAngle {
            id: req_str(angle_obj, "id", &item_path)?,
            name: req_str(angle_obj, "name", &item_path)?,
            asset_id: opt_str(angle_obj, "assetId", &item_path)?.filter(|s| !s.is_empty()),
            source_in: MediaTime::from_ticks(
                opt_i64(angle_obj, "sourceIn", &item_path)?.unwrap_or(0),
            ),
        });
    }
    Ok(Some(MulticamContent {
        angles,
        active_angle_id: req_str(obj, "activeAngleId", &mpath)?,
    }))
}

// --- project-level collections ---

fn parse_captions(value: Option<&Value>, path: &str) -> Result<Vec<CaptionCue>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| invalid(path, "project captions must be an array"))?;
    let mut out = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let item_path = format!("{path}.captions[{index}]");
        let obj = as_object(item, &item_path)?;
        let text = req_str(obj, "text", &item_path)?;
        let cue = CaptionCue::new(
            req_str(obj, "id", &item_path)?,
            MediaTime::from_ticks(req_i64(obj, "start", &item_path)?),
            MediaTime::from_ticks(req_i64(obj, "end", &item_path)?),
            text,
        )
        .map_err(|e| invalid(&item_path, e.to_string()))?;
        out.push(cue);
    }
    Ok(out)
}

fn parse_markers(value: Option<&Value>, path: &str) -> Result<Vec<Marker>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| invalid(path, "project markers must be an array"))?;
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let item_path = format!("{path}.markers[{index}]");
            let obj = as_object(item, &item_path)?;
            Ok(Marker {
                id: req_str(obj, "id", &item_path)?,
                time: MediaTime::from_ticks(req_i64(obj, "time", &item_path)?),
                name: req_str(obj, "name", &item_path)?,
            })
        })
        .collect()
}

fn parse_background(
    value: Option<&Value>,
    path: &str,
) -> Result<Option<Background>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let obj = as_object(value, &format!("{path}.background"))?;
    let bpath = format!("{path}.background");
    match obj.get("kind").and_then(Value::as_str) {
        Some("color") => Ok(Some(Background::Color(req_str(obj, "color", &bpath)?))),
        Some("gradient") => Ok(Some(Background::Gradient {
            from: req_str(obj, "from", &bpath)?,
            to: req_str(obj, "to", &bpath)?,
            angle: req_f32(obj, "angle", &bpath)?,
        })),
        _ => Err(invalid(&bpath, "background kind must be color|gradient")),
    }
}

fn transition_type_from_str(s: &str) -> Option<TransitionType> {
    match s {
        // CLI-era files wrote the camelCase spelling.
        "cross-dissolve" | "crossDissolve" => Some(TransitionType::CrossDissolve),
        "fade" => Some(TransitionType::Fade),
        "wipe" => Some(TransitionType::Wipe),
        "slide" => Some(TransitionType::Slide),
        "zoom" => Some(TransitionType::Zoom),
        "blur" => Some(TransitionType::Blur),
        _ => None,
    }
}

fn transition_type_to_str(t: TransitionType) -> &'static str {
    match t {
        TransitionType::CrossDissolve => "cross-dissolve",
        TransitionType::Fade => "fade",
        TransitionType::Wipe => "wipe",
        TransitionType::Slide => "slide",
        TransitionType::Zoom => "zoom",
        TransitionType::Blur => "blur",
    }
}

fn transition_direction_from_str(s: &str) -> Option<TransitionDirection> {
    match s {
        "left" => Some(TransitionDirection::Left),
        "right" => Some(TransitionDirection::Right),
        "up" => Some(TransitionDirection::Up),
        "down" => Some(TransitionDirection::Down),
        _ => None,
    }
}

fn transition_direction_to_str(d: TransitionDirection) -> &'static str {
    match d {
        TransitionDirection::Left => "left",
        TransitionDirection::Right => "right",
        TransitionDirection::Up => "up",
        TransitionDirection::Down => "down",
    }
}

fn parse_transitions(
    value: Option<&Value>,
    path: &str,
) -> Result<Vec<ClipTransition>, ProjectFileError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    if matches!(value, Value::Null) {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or_else(|| invalid(path, "project transitions must be an array"))?;
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let item_path = format!("{path}.transitions[{index}]");
            let obj = as_object(item, &item_path)?;
            let type_name = match obj.get("type") {
                Some(_) => req_str(obj, "type", &item_path)?,
                // CLI-era files used `kind` for the same field.
                None => req_str(obj, "kind", &item_path)?,
            };
            let kind = transition_type_from_str(&type_name).ok_or_else(|| {
                invalid(&item_path, format!("unknown transition type: {type_name}"))
            })?;
            let direction = match opt_str(obj, "direction", &item_path)? {
                None => None,
                Some(name) => Some(transition_direction_from_str(&name).ok_or_else(|| {
                    invalid(&item_path, format!("unknown transition direction: {name}"))
                })?),
            };
            let duration = match obj.get("durationTicks") {
                Some(_) => req_i64(obj, "durationTicks", &item_path)?,
                // CLI-era files used `duration` for the same field.
                None => req_i64(obj, "duration", &item_path)?,
            };
            Ok(ClipTransition {
                id: req_str(obj, "id", &item_path)?,
                track_id: req_str(obj, "trackId", &item_path)?,
                at: MediaTime::from_ticks(req_i64(obj, "at", &item_path)?),
                duration: MediaTime::from_ticks(duration),
                kind,
                direction,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Document serialization (vicut-core -> web JSON)
// ---------------------------------------------------------------------------

fn project_to_json(project: &Project) -> Value {
    let overlay: Vec<Value> = project.tracks.overlay.iter().map(track_to_json).collect();
    let audio: Vec<Value> = project.tracks.audio.iter().map(track_to_json).collect();
    let mut doc = Map::new();
    doc.insert("id".to_string(), Value::String(project.id.clone()));
    doc.insert("name".to_string(), Value::String(project.name.clone()));
    doc.insert("width".to_string(), Value::from(project.width));
    doc.insert("height".to_string(), Value::from(project.height));
    doc.insert(
        "fps".to_string(),
        serde_json::json!({
            "numerator": project.fps.numerator,
            "denominator": project.fps.denominator,
        }),
    );
    doc.insert(
        "tracks".to_string(),
        serde_json::json!({
            "overlay": overlay,
            "main": track_to_json(&project.tracks.main),
            "audio": audio,
        }),
    );
    if !project.captions.is_empty() {
        doc.insert(
            "captions".to_string(),
            Value::Array(project.captions.iter().map(caption_to_json).collect()),
        );
    }
    if let Some(style) = &project.caption_style {
        doc.insert("captionStyle".to_string(), caption_style_to_json(style));
    }
    if !project.markers.is_empty() {
        doc.insert(
            "markers".to_string(),
            Value::Array(project.markers.iter().map(marker_to_json).collect()),
        );
    }
    if let Some(background) = &project.background {
        doc.insert("background".to_string(), background_to_json(background));
    }
    if !project.transitions.is_empty() {
        doc.insert(
            "transitions".to_string(),
            Value::Array(project.transitions.iter().map(transition_to_json).collect()),
        );
    }
    Value::Object(doc)
}

fn track_kind_to_str(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Overlay => "overlay",
        TrackKind::Main => "main",
        TrackKind::Audio => "audio",
    }
}

fn track_to_json(track: &Track) -> Value {
    serde_json::json!({
        "id": track.id,
        "kind": track_kind_to_str(track.kind),
        "name": track.name,
        "clips": track.clips.iter().map(clip_to_json).collect::<Vec<_>>(),
        "muted": track.muted,
        "locked": track.locked,
        "visible": track.visible,
        "solo": track.solo,
    })
}

fn clip_to_json(clip: &Clip) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_string(), Value::String(clip.id.clone()));
    obj.insert("trackId".to_string(), Value::String(clip.track_id.clone()));
    obj.insert("name".to_string(), Value::String(clip.name.clone()));
    obj.insert("start".to_string(), Value::from(clip.start.as_ticks()));
    obj.insert(
        "duration".to_string(),
        Value::from(clip.duration.as_ticks()),
    );
    obj.insert(
        "sourceIn".to_string(),
        Value::from(clip.source_in.as_ticks()),
    );
    obj.insert("speed".to_string(), serde_json::json!(clip.speed));
    obj.insert("volume".to_string(), serde_json::json!(clip.volume));
    if clip.fade_in.as_ticks() != 0 {
        obj.insert(
            "fadeInTicks".to_string(),
            Value::from(clip.fade_in.as_ticks()),
        );
    }
    if clip.fade_out.as_ticks() != 0 {
        obj.insert(
            "fadeOutTicks".to_string(),
            Value::from(clip.fade_out.as_ticks()),
        );
    }
    if let Some(asset_id) = &clip.asset_id {
        obj.insert("assetId".to_string(), Value::String(asset_id.clone()));
    }
    if let Some(group) = &clip.link_group_id {
        obj.insert("linkGroup".to_string(), Value::String(group.clone()));
    }
    if let Some(label) = &clip.color_label {
        obj.insert("colorLabel".to_string(), Value::String(label.clone()));
    }
    let keyframes = keyframes_to_json(&clip.keyframes);
    if !keyframes.is_empty() {
        obj.insert("keyframes".to_string(), Value::Object(keyframes));
    }
    if !clip.effects.is_empty() {
        obj.insert(
            "effects".to_string(),
            Value::Array(clip.effects.iter().map(effect_to_json).collect()),
        );
    }
    if let Some(transform) = transform_to_json(&clip.transform) {
        obj.insert("transform".to_string(), transform);
    }
    if let Some(time_map) = time_map_to_json(&clip.time_map) {
        obj.insert("timeMap".to_string(), time_map);
    }
    if let Some(text) = &clip.text {
        obj.insert("text".to_string(), text_style_to_json(text));
    }
    if let Some(compound) = &clip.compound {
        obj.insert("compound".to_string(), compound_to_json(compound));
    }
    if let Some(adjustment) = &clip.adjustment {
        obj.insert("adjustment".to_string(), adjustment_to_json(adjustment));
    }
    if let Some(tracking) = &clip.tracking {
        obj.insert("tracking".to_string(), tracking_to_json(tracking));
    }
    if let Some(multicam) = &clip.multicam {
        obj.insert("multicam".to_string(), multicam_to_json(multicam));
    }
    Value::Object(obj)
}

pub fn keyframes_to_json(keys: &[Keyframe]) -> Map<String, Value> {
    let mut grouped: BTreeMap<&str, Vec<&Keyframe>> = BTreeMap::new();
    for key in keys {
        grouped
            .entry(anim_prop_to_str(key.prop))
            .or_default()
            .push(key);
    }
    let mut out = Map::new();
    for (prop, mut group) in grouped {
        group.sort_by(|a, b| {
            a.time
                .as_ticks()
                .cmp(&b.time.as_ticks())
                .then_with(|| a.id.cmp(&b.id))
        });
        out.insert(
            prop.to_string(),
            Value::Array(group.iter().map(|k| keyframe_to_json(k)).collect()),
        );
    }
    out
}

fn keyframe_to_json(key: &Keyframe) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_string(), Value::String(key.id.clone()));
    obj.insert("time".to_string(), Value::from(key.time.as_ticks()));
    obj.insert("value".to_string(), serde_json::json!(key.value));
    obj.insert(
        "easing".to_string(),
        Value::String(easing_to_str(&key.easing).to_string()),
    );
    if let Easing::Bezier { x1, y1, x2, y2 } = key.easing {
        obj.insert(
            "handles".to_string(),
            serde_json::json!({ "x1": x1, "y1": y1, "x2": x2, "y2": y2 }),
        );
    }
    Value::Object(obj)
}

pub fn effect_to_json(effect: &Effect) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_string(), Value::String(effect.id.clone()));
    obj.insert(
        "type".to_string(),
        Value::String(effect_type_to_str(effect.effect_type).to_string()),
    );
    obj.insert("amount".to_string(), serde_json::json!(effect.amount));
    if let Some(opacity) = effect.opacity {
        obj.insert("opacity".to_string(), serde_json::json!(opacity));
    }
    if let Some(mask) = &effect.mask {
        obj.insert(
            "mask".to_string(),
            serde_json::json!({
                "kind": match mask.kind { MaskKind::Rect => "rect", MaskKind::Ellipse => "ellipse" },
                "x": mask.x, "y": mask.y, "w": mask.w, "h": mask.h,
                "feather": mask.feather,
                "invert": mask.invert,
                "rotation": mask.rotation,
            }),
        );
    }
    if let Some(params) = &effect.params {
        obj.insert("params".to_string(), effect_params_to_json(params));
    }
    Value::Object(obj)
}

fn effect_params_to_json(params: &EffectParams) -> Value {
    let mut obj = Map::new();
    if let Some(color) = &params.color {
        obj.insert("color".to_string(), Value::String(color.clone()));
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
    if let Some(curve) = &params.curve {
        let channel = |points: &[CurvePoint]| {
            points
                .iter()
                .map(|p| serde_json::json!({ "x": p.x, "y": p.y }))
                .collect::<Vec<_>>()
        };
        let mut curve_obj = Map::new();
        if !curve.master.is_empty() {
            curve_obj.insert("master".to_string(), Value::Array(channel(&curve.master)));
        }
        if !curve.r.is_empty() {
            curve_obj.insert("r".to_string(), Value::Array(channel(&curve.r)));
        }
        if !curve.g.is_empty() {
            curve_obj.insert("g".to_string(), Value::Array(channel(&curve.g)));
        }
        if !curve.b.is_empty() {
            curve_obj.insert("b".to_string(), Value::Array(channel(&curve.b)));
        }
        obj.insert("curve".to_string(), Value::Object(curve_obj));
    }
    if let Some(wheels) = &params.wheels {
        obj.insert(
            "wheels".to_string(),
            serde_json::json!({
                "lift": wheels.lift, "gamma": wheels.gamma, "gain": wheels.gain,
            }),
        );
    }
    if let Some(preset) = &params.lut_preset {
        obj.insert("lutPreset".to_string(), Value::String(preset.clone()));
    }
    if let Some(lut) = &params.lut {
        let mut lut_obj = Map::new();
        lut_obj.insert("size".to_string(), Value::from(lut.size));
        lut_obj.insert(
            "table".to_string(),
            Value::Array(lut.table.iter().map(|v| serde_json::json!(v)).collect()),
        );
        if let Some(title) = &lut.title {
            lut_obj.insert("title".to_string(), Value::String(title.clone()));
        }
        obj.insert("lut".to_string(), Value::Object(lut_obj));
    }
    Value::Object(obj)
}

pub fn transform_to_json(transform: &ClipTransform) -> Option<Value> {
    if *transform == ClipTransform::default() {
        return None;
    }
    let mut obj = Map::new();
    let mut set = |key: &str, v: Option<f32>| {
        if let Some(v) = v {
            obj.insert(key.to_string(), serde_json::json!(v));
        }
    };
    set("x", transform.x);
    set("y", transform.y);
    set("scale", transform.scale);
    set("scaleX", transform.scale_x);
    set("scaleY", transform.scale_y);
    set("rotation", transform.rotation);
    set("anchorX", transform.anchor_x);
    set("anchorY", transform.anchor_y);
    set("opacity", transform.opacity);
    set("cropLeft", transform.crop_left);
    set("cropTop", transform.crop_top);
    set("cropRight", transform.crop_right);
    set("cropBottom", transform.crop_bottom);
    set("cornerRadius", transform.corner_radius_px);
    set("shadowDx", transform.shadow_dx);
    set("shadowDy", transform.shadow_dy);
    set("shadowBlur", transform.shadow_blur);
    set("shadowOpacity", transform.shadow_opacity);
    if let Some(color) = &transform.shadow_color {
        obj.insert("shadowColor".to_string(), Value::String(color.clone()));
    }
    if transform.flip_h {
        obj.insert("flipH".to_string(), Value::Bool(true));
    }
    if transform.flip_v {
        obj.insert("flipV".to_string(), Value::Bool(true));
    }
    if transform.blend != BlendMode::Normal {
        obj.insert(
            "blend".to_string(),
            Value::String(blend_to_str(transform.blend).to_string()),
        );
    }
    Some(Value::Object(obj))
}

pub fn time_map_to_json(time_map: &ClipTimeMap) -> Option<Value> {
    if *time_map == ClipTimeMap::default() {
        return None;
    }
    let mut obj = Map::new();
    if time_map.reverse {
        obj.insert("reverse".to_string(), Value::Bool(true));
    }
    if time_map.freeze {
        obj.insert("freeze".to_string(), Value::Bool(true));
    }
    if let Some(offset) = time_map.freeze_offset {
        obj.insert("freezeOffset".to_string(), Value::from(offset.as_ticks()));
    }
    if !time_map.speed_keys.is_empty() {
        obj.insert(
            "speedKeys".to_string(),
            Value::Array(
                time_map
                    .speed_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({ "id": k.id, "time": k.time.as_ticks(), "speed": k.speed })
                    })
                    .collect(),
            ),
        );
    }
    if !time_map.remap_keys.is_empty() {
        obj.insert(
            "remapKeys".to_string(),
            Value::Array(
                time_map
                    .remap_keys
                    .iter()
                    .map(|k| {
                        serde_json::json!({ "id": k.id, "time": k.time.as_ticks(), "source": k.source.as_ticks() })
                    })
                    .collect(),
            ),
        );
    }
    Some(Value::Object(obj))
}

pub fn text_style_to_json(text: &TextStyle) -> Value {
    let mut obj = Map::new();
    obj.insert("text".to_string(), Value::String(text.text.clone()));
    obj.insert(
        "fontFamily".to_string(),
        Value::String(text.font_family.clone()),
    );
    obj.insert(
        "fontSizePx".to_string(),
        serde_json::json!(text.font_size_px),
    );
    obj.insert(
        "fontWeight".to_string(),
        Value::from(u32::from(text.font_weight)),
    );
    obj.insert(
        "align".to_string(),
        Value::String(text_align_to_str(text.align).to_string()),
    );
    obj.insert("color".to_string(), Value::String(text.color.clone()));
    if let Some(stroke) = &text.stroke {
        obj.insert(
            "stroke".to_string(),
            serde_json::json!({ "color": stroke.color, "widthPx": stroke.width_px }),
        );
    }
    if let Some(shadow) = &text.shadow {
        obj.insert(
            "shadow".to_string(),
            serde_json::json!({
                "color": shadow.color, "blurPx": shadow.blur_px,
                "offsetX": shadow.offset_x, "offsetY": shadow.offset_y,
            }),
        );
    }
    if let Some(background) = &text.background {
        let mut bg = Map::new();
        bg.insert("color".to_string(), Value::String(background.color.clone()));
        if let Some(padding) = background.padding_px {
            bg.insert("paddingPx".to_string(), serde_json::json!(padding));
        }
        if let Some(radius) = background.radius_px {
            bg.insert("radiusPx".to_string(), serde_json::json!(radius));
        }
        obj.insert("background".to_string(), Value::Object(bg));
    }
    obj.insert(
        "position".to_string(),
        serde_json::json!({ "x": text.position.x, "y": text.position.y }),
    );
    if let Some(anchor) = &text.anchor {
        obj.insert(
            "anchor".to_string(),
            serde_json::json!({ "x": anchor.x, "y": anchor.y }),
        );
    }
    if let Some(max_width) = text.max_width_frac {
        obj.insert("maxWidthFrac".to_string(), serde_json::json!(max_width));
    }
    if let Some(line_height) = text.line_height {
        obj.insert("lineHeight".to_string(), serde_json::json!(line_height));
    }
    Value::Object(obj)
}

pub fn caption_style_to_json(style: &CaptionStyle) -> Value {
    let mut obj = Map::new();
    obj.insert(
        "fontFamily".to_string(),
        Value::String(style.font_family.clone()),
    );
    obj.insert(
        "fontSizePx".to_string(),
        serde_json::json!(style.font_size_px),
    );
    obj.insert(
        "fontWeight".to_string(),
        Value::from(u32::from(style.font_weight)),
    );
    obj.insert(
        "align".to_string(),
        Value::String(text_align_to_str(style.align).to_string()),
    );
    obj.insert("color".to_string(), Value::String(style.color.clone()));
    obj.insert(
        "backgroundColor".to_string(),
        Value::String(style.background_color.clone()),
    );
    obj.insert(
        "backgroundOpacity".to_string(),
        serde_json::json!(style.background_opacity),
    );
    if let Some(stroke) = &style.stroke {
        obj.insert(
            "stroke".to_string(),
            serde_json::json!({ "color": stroke.color, "widthPx": stroke.width_px }),
        );
    }
    if let Some(shadow) = &style.shadow {
        obj.insert(
            "shadow".to_string(),
            serde_json::json!({
                "color": shadow.color, "blurPx": shadow.blur_px,
                "offsetX": shadow.offset_x, "offsetY": shadow.offset_y,
            }),
        );
    }
    obj.insert(
        "placement".to_string(),
        Value::String(
            match style.placement {
                CaptionPlacement::Bottom => "bottom",
                CaptionPlacement::Top => "top",
            }
            .to_string(),
        ),
    );
    Value::Object(obj)
}

fn compound_to_json(compound: &CompoundContent) -> Value {
    Value::Object({
        let mut obj = Map::new();
        obj.insert(
            "clips".to_string(),
            Value::Array(
                compound
                    .clips
                    .iter()
                    .map(|c| {
                        let mut child = Map::new();
                        child.insert("id".to_string(), Value::String(c.id.clone()));
                        child.insert("name".to_string(), Value::String(c.name.clone()));
                        child.insert("start".to_string(), Value::from(c.start.as_ticks()));
                        child.insert("duration".to_string(), Value::from(c.duration.as_ticks()));
                        child.insert("sourceIn".to_string(), Value::from(c.source_in.as_ticks()));
                        child.insert("speed".to_string(), serde_json::json!(c.speed));
                        child.insert("volume".to_string(), serde_json::json!(c.volume));
                        if let Some(asset_id) = &c.asset_id {
                            child.insert("assetId".to_string(), Value::String(asset_id.clone()));
                        }
                        Value::Object(child)
                    })
                    .collect(),
            ),
        );
        obj
    })
}

fn adjustment_to_json(adjustment: &AdjustmentContent) -> Value {
    let mut obj = Map::new();
    obj.insert(
        "effects".to_string(),
        Value::Array(adjustment.effects.iter().map(effect_to_json).collect()),
    );
    if let Some(strength) = adjustment.strength {
        obj.insert("strength".to_string(), serde_json::json!(strength));
    }
    Value::Object(obj)
}

fn tracking_to_json(tracking: &MotionTrack) -> Value {
    serde_json::json!({
        "id": tracking.id,
        "name": tracking.name,
        "samples": tracking.samples.iter().map(|s| {
            serde_json::json!({ "time": s.time.as_ticks(), "x": s.x, "y": s.y })
        }).collect::<Vec<_>>(),
        "source": match tracking.source {
            TrackSource::Manual => "manual",
            TrackSource::Detector => "detector",
        },
    })
}

fn multicam_to_json(multicam: &MulticamContent) -> Value {
    serde_json::json!({
        "angles": multicam.angles.iter().map(|a| {
            let mut angle = Map::new();
            angle.insert("id".to_string(), Value::String(a.id.clone()));
            angle.insert("name".to_string(), Value::String(a.name.clone()));
            if let Some(asset_id) = &a.asset_id {
                angle.insert("assetId".to_string(), Value::String(asset_id.clone()));
            }
            angle.insert("sourceIn".to_string(), Value::from(a.source_in.as_ticks()));
            Value::Object(angle)
        }).collect::<Vec<_>>(),
        "activeAngleId": multicam.active_angle_id,
    })
}

fn caption_to_json(cue: &CaptionCue) -> Value {
    serde_json::json!({
        "id": cue.id,
        "start": cue.start.as_ticks(),
        "end": cue.end.as_ticks(),
        "text": cue.text,
    })
}

fn marker_to_json(marker: &Marker) -> Value {
    serde_json::json!({ "id": marker.id, "time": marker.time.as_ticks(), "name": marker.name })
}

fn background_to_json(background: &Background) -> Value {
    match background {
        Background::Color(color) => serde_json::json!({ "kind": "color", "color": color }),
        Background::Gradient { from, to, angle } => {
            serde_json::json!({ "kind": "gradient", "from": from, "to": to, "angle": angle })
        }
    }
}

fn transition_to_json(transition: &ClipTransition) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_string(), Value::String(transition.id.clone()));
    obj.insert(
        "trackId".to_string(),
        Value::String(transition.track_id.clone()),
    );
    obj.insert("at".to_string(), Value::from(transition.at.as_ticks()));
    obj.insert(
        "durationTicks".to_string(),
        Value::from(transition.duration.as_ticks()),
    );
    obj.insert(
        "type".to_string(),
        Value::String(transition_type_to_str(transition.kind).to_string()),
    );
    if let Some(direction) = transition.direction {
        obj.insert(
            "direction".to_string(),
            Value::String(transition_direction_to_str(direction).to_string()),
        );
    }
    Value::Object(obj)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn web_envelope(project: Value) -> String {
        serde_json::json!({ "version": 4, "project": project }).to_string()
    }

    fn minimal_project() -> Value {
        serde_json::json!({
            "id": "proj_1",
            "name": "Hello",
            "width": 1920,
            "height": 1080,
            "fps": { "numerator": 30, "denominator": 1 },
            "updatedAt": "2026-10-03T00:00:00.000Z",
            "tracks": {
                "overlay": [],
                "main": {
                    "id": "track_main", "kind": "main", "name": "Main",
                    "clips": [
                        {
                            "id": "clip_1", "trackId": "track_main", "name": "A",
                            "start": 0, "duration": 120000, "sourceIn": 0,
                            "speed": 1, "volume": 1, "assetId": "asset_1",
                            "fadeInTicks": 1200, "fadeOutTicks": 2400,
                        }
                    ],
                    "muted": false, "locked": false, "visible": true, "solo": false,
                },
                "audio": [],
            },
            "captions": [{ "id": "cue_1", "start": 0, "end": 60000, "text": "Hi" }],
            "markers": [{ "id": "mk_1", "time": 60000, "name": "Intro" }],
            "background": { "kind": "color", "color": "#112233" },
            "transitions": [],
        })
    }

    #[test]
    fn loads_web_v4_envelope() {
        let loaded = load_json(&web_envelope(minimal_project())).expect("loads");
        assert_eq!(loaded.project.name, "Hello");
        assert_eq!(loaded.project.tracks.main.clips.len(), 1);
        let clip = &loaded.project.tracks.main.clips[0];
        assert_eq!(clip.asset_id.as_deref(), Some("asset_1"));
        assert_eq!(clip.fade_in.as_ticks(), 1200);
        assert_eq!(loaded.project.captions.len(), 1);
        assert_eq!(loaded.project.markers.len(), 1);
        assert!(matches!(
            loaded.project.background,
            Some(Background::Color(ref c)) if c == "#112233"
        ));
    }

    #[test]
    fn round_trip_is_stable() {
        let loaded = load_json(&web_envelope(minimal_project())).expect("loads");
        let saved = save_json(&loaded.project, &loaded.extras);
        let reparsed: Value = serde_json::from_str(&saved).expect("valid json");
        assert_eq!(reparsed["version"], 4);
        let reloaded = load_json(&saved).expect("reloads");
        assert_eq!(reloaded.project, loaded.project);
        // Second save is byte-stable apart from the fresh timestamp.
        let saved_again = save_json(&reloaded.project, &reloaded.extras);
        let strip_updated_at = |s: &str| {
            let mut v: Value = serde_json::from_str(s).expect("json");
            if let Some(doc) = v.get_mut("project").and_then(Value::as_object_mut) {
                doc.remove("updatedAt");
            }
            serde_json::to_string(&v).expect("json")
        };
        assert_eq!(strip_updated_at(&saved), strip_updated_at(&saved_again));
    }

    #[test]
    fn migrates_bare_v0_docs() {
        let mut bare = minimal_project();
        bare.as_object_mut().unwrap().remove("updatedAt");
        let main = bare["tracks"]["main"].as_object().unwrap().clone();
        let mut main = main;
        main.remove("visible");
        main.remove("solo");
        bare["tracks"]["main"] = Value::Object(main);
        let loaded = load_json(&bare.to_string()).expect("v0 loads");
        assert!(loaded.project.tracks.main.visible);
        assert!(!loaded.project.tracks.main.solo);
    }

    #[test]
    fn rejects_future_versions() {
        let err = load_json("{\"version\":99,\"project\":{}}").unwrap_err();
        assert_eq!(err, ProjectFileError::UnsupportedVersion(99));
    }

    #[test]
    fn rejects_garbage_json() {
        assert!(matches!(
            load_json("nope {"),
            Err(ProjectFileError::Parse(_))
        ));
        assert!(matches!(
            load_json("[1,2]"),
            Err(ProjectFileError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_overlapping_clips() {
        let mut project = minimal_project();
        project["tracks"]["main"]["clips"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "clip_2", "trackId": "track_main", "name": "B",
                "start": 60000, "duration": 120000, "sourceIn": 0,
                "speed": 1, "volume": 1,
            }));
        let err = load_json(&web_envelope(project)).unwrap_err();
        assert!(matches!(err, ProjectFileError::Invalid(_)), "{err:?}");
    }

    #[test]
    fn preserves_web_only_payloads() {
        let mut project = minimal_project();
        project["tracks"]["main"]["ducking"] = serde_json::json!({
            "sourceTrackId": "track_dialog",
            "depthDb": 6,
            "attackTicks": 1200,
            "releaseTicks": 2400,
        });
        project["tracks"]["main"]["clips"][0]["audioFx"] =
            serde_json::json!({ "pitchSt": 2, "normGainDb": 1.5 });
        let loaded = load_json(&web_envelope(project)).expect("loads");
        assert!(loaded.extras.track_extra.contains_key("track_main"));
        assert!(loaded.extras.clip_extra.contains_key("clip_1"));
        let saved: Value =
            serde_json::from_str(&save_json(&loaded.project, &loaded.extras)).expect("json");
        let doc = &saved["project"];
        assert_eq!(doc["tracks"]["main"]["ducking"]["depthDb"], 6);
        assert_eq!(doc["tracks"]["main"]["clips"][0]["audioFx"]["pitchSt"], 2);
    }

    #[test]
    fn preserves_compound_child_extras() {
        let mut project = minimal_project();
        project["tracks"]["main"]["clips"][0]["compound"] = serde_json::json!({
            "clips": [
                {
                    "id": "child_1", "name": "nested", "start": 0, "duration": 60000,
                    "sourceIn": 0, "speed": 1, "volume": 1, "assetId": "asset_1",
                    "fadeInTicks": 100, "keyframes": { "opacity": [] },
                }
            ]
        });
        // Compound parents carry no render fields of their own.
        let clips = project["tracks"]["main"]["clips"].as_array_mut().unwrap();
        let clip = clips[0].as_object_mut().unwrap();
        clip.remove("assetId");
        clip.remove("fadeInTicks");
        clip.remove("fadeOutTicks");
        let loaded = load_json(&web_envelope(project)).expect("loads");
        assert!(loaded.extras.compound_child_extra.contains_key("child_1"));
        let saved: Value =
            serde_json::from_str(&save_json(&loaded.project, &loaded.extras)).expect("json");
        let child = &saved["project"]["tracks"]["main"]["clips"][0]["compound"]["clips"][0];
        assert_eq!(child["fadeInTicks"], 100);
    }

    #[test]
    fn round_trips_motion_and_effects() {
        let mut project = minimal_project();
        let clip = project["tracks"]["main"]["clips"][0]
            .as_object_mut()
            .unwrap();
        clip.insert(
            "keyframes".to_string(),
            serde_json::json!({
                "opacity": [{ "id": "k1", "time": 0, "value": 0.0, "easing": "easeIn" }],
                "x": [{ "id": "k2", "time": 60000, "value": 12.0, "easing": "bezier",
                        "handles": { "x1": 0.25, "y1": 0.1, "x2": 0.25, "y2": 1.0 } }],
            }),
        );
        clip.insert(
            "effects".to_string(),
            serde_json::json!([
                { "id": "e1", "type": "blur", "amount": 4.0 },
                { "id": "e2", "type": "brightness", "amount": 1.2, "opacity": 0.5,
                  "mask": { "kind": "rect", "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5, "feather": 0.05 } },
            ]),
        );
        clip.insert(
            "transform".to_string(),
            serde_json::json!({ "x": 10.0, "scale": 1.5, "flipH": true, "blend": "screen" }),
        );
        clip.insert(
            "timeMap".to_string(),
            serde_json::json!({ "reverse": true, "speedKeys": [{ "id": "s1", "time": 0, "speed": 2.0 }] }),
        );
        clip.insert(
            "text".to_string(),
            serde_json::json!({
                "text": "Title", "fontFamily": "Inter", "fontSizePx": 64.0, "fontWeight": 600,
                "align": "center", "color": "#ffffff", "position": { "x": 0.5, "y": 0.5 },
            }),
        );
        let loaded = load_json(&web_envelope(project)).expect("loads");
        let clip = &loaded.project.tracks.main.clips[0];
        assert_eq!(clip.keyframes.len(), 2);
        assert_eq!(clip.effects.len(), 2);
        assert_eq!(clip.transform.x, Some(10.0));
        assert!(clip.time_map.reverse);
        assert!(clip.text.is_some());
        let saved = save_json(&loaded.project, &loaded.extras);
        let reloaded = load_json(&saved).expect("reloads");
        assert_eq!(reloaded.project, loaded.project);
    }

    #[test]
    fn writes_envelope_the_web_accepts() {
        let loaded = load_json(&web_envelope(minimal_project())).expect("loads");
        let saved: Value =
            serde_json::from_str(&save_json(&loaded.project, &loaded.extras)).expect("json");
        // Envelope + camelCase identity the web requires.
        assert_eq!(saved["version"], 4);
        let doc = &saved["project"];
        for key in [
            "id",
            "name",
            "width",
            "height",
            "fps",
            "tracks",
            "updatedAt",
        ] {
            assert!(doc.get(key).is_some(), "missing {key}");
        }
        let clip = &doc["tracks"]["main"]["clips"][0];
        for key in [
            "id", "trackId", "name", "start", "duration", "sourceIn", "speed", "volume",
        ] {
            assert!(clip.get(key).is_some(), "missing clip.{key}");
        }
    }

    #[test]
    fn now_iso_utc_is_parseable() {
        let stamp = now_iso_utc();
        assert!(stamp.ends_with('Z'));
        assert!(stamp.contains('T'));
    }

    #[test]
    fn cli_subset_round_trips() {
        // The CLI accepts fps as a number or a string; both normalize to the
        // canonical object on save.
        let mut project = minimal_project();
        project["fps"] = serde_json::json!(30);
        let loaded = load_json(&project.to_string()).expect("numeric fps loads");
        assert_eq!(loaded.project.fps, FrameRate::fps30());

        project["fps"] = serde_json::json!("30000/1001");
        let loaded = parse_json(&web_envelope(project)).expect("string fps loads");
        assert_eq!(
            loaded.project.fps,
            FrameRate::new(30000, 1001),
            "fractional fps string"
        );
    }

    #[test]
    fn accepts_cli_transition_spelling() {
        let mut project = minimal_project();
        // CLI-era shape: `kind`/`duration` keys and camelCase type.
        project["transitions"] = serde_json::json!([{
            "id": "tr_1", "trackId": "track_main", "at": 0, "duration": 12000,
            "kind": "crossDissolve", "direction": "left",
        }]);
        let loaded = parse_json(&web_envelope(project)).expect("cli transition loads");
        let tr = &loaded.project.transitions[0];
        assert_eq!(tr.kind, TransitionType::CrossDissolve);
        assert_eq!(tr.duration.as_ticks(), 12000);
        assert_eq!(tr.direction, Some(TransitionDirection::Left));
        // Canonical save writes the desktop spelling, which still reloads.
        let saved = save_json(&loaded.project, &loaded.extras);
        let reloaded = load_json(&saved).expect("reloads");
        assert_eq!(reloaded.project.transitions, loaded.project.transitions);
    }

    #[test]
    fn unknown_keys_are_tolerated_and_preserved() {
        let mut project = minimal_project();
        project["futureFeature"] = serde_json::json!({ "a": 1 });
        project["tracks"]["main"]["clips"][0]["futureClip"] = serde_json::json!(true);
        let loaded = load_json(&web_envelope(project)).expect("loads");
        assert!(loaded.extras.project_extra.contains_key("futureFeature"));
        assert!(
            loaded.extras.clip_extra["clip_1"].contains_key("futureClip"),
            "unknown clip key stashed"
        );
        let saved: Value =
            serde_json::from_str(&save_json(&loaded.project, &loaded.extras)).expect("json");
        assert_eq!(saved["project"]["futureFeature"]["a"], 1);
        assert_eq!(
            saved["project"]["tracks"]["main"]["clips"][0]["futureClip"],
            true
        );
    }

    #[test]
    fn parse_json_does_not_validate_or_reject_versions() {
        // `vicut validate` relies on this: version 99 and a broken document
        // must still parse so the problems can be reported.
        let mut project = minimal_project();
        project["tracks"]["main"]["clips"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "clip_2", "trackId": "track_main", "name": "B",
                "start": 60000, "duration": 120000, "sourceIn": 0,
                "speed": 1, "volume": 1,
            }));
        let text = serde_json::json!({ "version": 99, "project": project }).to_string();
        assert!(parse_json(&text).is_ok());
        assert!(matches!(
            load_json(&text),
            Err(ProjectFileError::UnsupportedVersion(99))
        ));
    }
}
