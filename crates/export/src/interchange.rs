//! Timeline interchange exporters: FCPXML 1.10 and OpenTimelineIO (`.otio`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use vicut_core::{Project, TICKS_PER_SECOND, TrackKind};

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

/// Export a VICUT [`Project`] to Final Cut Pro XML v1.10 (`fcpxml`).
#[must_use]
pub fn to_fcpxml(project: &Project) -> String {
    let fps_num = project.fps.numerator.max(1);
    let fps_den = project.fps.denominator.max(1);
    let fps_int = (fps_num / fps_den).max(1);

    let mut asset_ids: BTreeMap<String, String> = BTreeMap::new();
    let mut next_res = 2_usize;
    for track in std::iter::once(&project.tracks.main)
        .chain(project.tracks.overlay.iter())
        .chain(project.tracks.audio.iter())
    {
        for clip in &track.clips {
            if let Some(asset_id) = clip.asset_id.as_deref()
                && !asset_id.is_empty()
                && !asset_ids.contains_key(asset_id)
            {
                asset_ids.insert(asset_id.to_string(), format!("r{next_res}"));
                next_res += 1;
            }
        }
    }

    let mut out = String::new();
    let _ = writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(out, r#"<!DOCTYPE fcpxml>"#);
    let _ = writeln!(out, r#"<fcpxml version="1.10">"#);
    let _ = writeln!(out, r#"  <resources>"#);
    let _ = writeln!(
        out,
        r#"    <format id="r1" name="FFVideoFormat{}p{fps_int}" frameDuration="{fps_den}/{fps_num}s" width="{}" height="{}"/>"#,
        project.height, project.width, project.height
    );
    for (asset_id, rid) in &asset_ids {
        let _ = writeln!(
            out,
            r#"    <asset id="{rid}" name="{}" src="file://{}" start="0s" hasVideo="1" hasAudio="1"/>"#,
            escape_xml(asset_id),
            escape_xml(asset_id),
        );
    }
    let _ = writeln!(out, r#"  </resources>"#);
    let _ = writeln!(out, r#"  <library>"#);
    let _ = writeln!(out, r#"    <event name="{}">"#, escape_xml(&project.name));
    let _ = writeln!(
        out,
        r#"      <project name="{}">"#,
        escape_xml(&project.name)
    );
    let _ = writeln!(
        out,
        r#"        <sequence format="r1" tcStart="0s" tcFormat="NDF">"#
    );
    let _ = writeln!(out, r#"          <spine>"#);
    for clip in &project.tracks.main.clips {
        let rid = clip
            .asset_id
            .as_deref()
            .and_then(|id| asset_ids.get(id))
            .map(String::as_str)
            .unwrap_or("r1");
        let offset = clip.start.as_ticks().max(0);
        let start = clip.source_in.as_ticks().max(0);
        let dur = clip.duration.as_ticks().max(1);
        let _ = writeln!(
            out,
            r#"            <asset-clip ref="{rid}" offset="{offset}/{TICKS_PER_SECOND}s" name="{}" start="{start}/{TICKS_PER_SECOND}s" duration="{dur}/{TICKS_PER_SECOND}s"/>"#,
            escape_xml(&clip.name),
        );
    }
    let _ = writeln!(out, r#"          </spine>"#);
    let _ = writeln!(out, r#"        </sequence>"#);
    let _ = writeln!(out, r#"      </project>"#);
    let _ = writeln!(out, r#"    </event>"#);
    let _ = writeln!(out, r#"  </library>"#);
    let _ = writeln!(out, r#"</fcpxml>"#);
    out
}

/// Export a VICUT [`Project`] to OpenTimelineIO JSON (`Timeline.1`).
#[must_use]
pub fn to_otio_json(project: &Project) -> String {
    let mut tracks_json = Vec::new();
    for track in std::iter::once(&project.tracks.main)
        .chain(project.tracks.overlay.iter())
        .chain(project.tracks.audio.iter())
    {
        let kind = match track.kind {
            TrackKind::Main | TrackKind::Overlay => "Video",
            TrackKind::Audio => "Audio",
        };
        let mut children = Vec::new();
        for clip in &track.clips {
            let start = clip.source_in.as_ticks().max(0);
            let dur = clip.duration.as_ticks().max(1);
            let asset_url = clip.asset_id.as_deref().unwrap_or("");
            children.push(format!(
                r#"{{"OTIO_SCHEMA":"Clip.2","name":"{}","source_range":{{"OTIO_SCHEMA":"TimeRange.1","start_time":{{"OTIO_SCHEMA":"RationalTime.1","value":{start},"rate":{TICKS_PER_SECOND}}},"duration":{{"OTIO_SCHEMA":"RationalTime.1","value":{dur},"rate":{TICKS_PER_SECOND}}}}},"media_reference":{{"OTIO_SCHEMA":"ExternalReference.1","target_url":"{}"}}}}"#,
                escape_json(&clip.name),
                escape_json(asset_url),
            ));
        }
        tracks_json.push(format!(
            r#"{{"OTIO_SCHEMA":"Track.1","name":"{}","kind":"{kind}","children":[{}]}}"#,
            escape_json(&track.name),
            children.join(",")
        ));
    }

    format!(
        r#"{{"OTIO_SCHEMA":"Timeline.1","name":"{}","tracks":{{"OTIO_SCHEMA":"Stack.1","children":[{}]}}}}"#,
        escape_json(&project.name),
        tracks_json.join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use vicut_core::{Clip, ClipTimeMap, ClipTransform, FrameRate, MediaTime};

    #[test]
    fn fcpxml_and_otio_emit_valid_structure() {
        let mut project =
            Project::new("p1", "Demo", 1920, 1080, FrameRate::new(30, 1), "main").unwrap();
        project.tracks.main.clips.push(Clip {
            id: "c1".into(),
            track_id: "main".into(),
            name: "Intro & Cut".into(),
            start: MediaTime::ZERO,
            duration: MediaTime::from_seconds(2.0),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            fade_in: MediaTime::ZERO,
            fade_out: MediaTime::ZERO,
            asset_id: Some("a1".into()),
            keyframes: Vec::new(),
            effects: Vec::new(),
            transform: ClipTransform::default(),
            time_map: ClipTimeMap::default(),
            text: None,
            compound: None,
            adjustment: None,
            tracking: None,
            multicam: None,
            link_group_id: None,
            color_label: None,
        });

        let xml = to_fcpxml(&project);
        assert!(xml.contains(r#"<fcpxml version="1.10">"#));
        assert!(xml.contains("Intro &amp; Cut"));
        assert!(xml.contains("<asset-clip ref=\"r2\""));

        let otio = to_otio_json(&project);
        assert!(otio.contains(r#""OTIO_SCHEMA":"Timeline.1""#));
        assert!(otio.contains(r#""OTIO_SCHEMA":"Clip.2""#));
        assert!(otio.contains(r#""target_url":"a1""#));
    }
}
