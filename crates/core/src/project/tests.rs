use super::*;
use crate::motion::{AnimProp, Easing};
use crate::time::FrameRate;

fn test_project() -> Project {
    Project::new("p1", "Demo", 1920, 1080, FrameRate::fps30(), "main").unwrap()
}

fn clip(id: &str, track: &str, start_ticks: i64, dur_ticks: i64) -> Clip {
    Clip {
        id: id.to_string(),
        track_id: track.to_string(),
        name: id.to_string(),
        start: MediaTime::from_ticks(start_ticks),
        duration: MediaTime::from_ticks(dur_ticks),
        source_in: MediaTime::ZERO,
        speed: 1.0,
        volume: 1.0,
        fade_in: MediaTime::ZERO,
        fade_out: MediaTime::ZERO,
        asset_id: None,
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
    }
}

#[test]
fn creates_project_with_main_track() {
    let p = test_project();
    assert_eq!(p.tracks.main.kind, TrackKind::Main);
    assert_eq!(p.duration(), MediaTime::ZERO);
}

#[test]
fn rejects_empty_name_and_bad_canvas() {
    assert_eq!(
        Project::new("x", "  ", 1920, 1080, FrameRate::fps30(), "m"),
        Err(ValidationError::EmptyName)
    );
    assert_eq!(
        Project::new("x", "ok", 0, 1080, FrameRate::fps30(), "m"),
        Err(ValidationError::InvalidCanvasSize)
    );
}

#[test]
fn adds_clips_sorted_and_detects_overlap() {
    let mut p = test_project();
    p.add_clip(clip("c2", "main", 4_000, 4_000)).unwrap();
    p.add_clip(clip("c1", "main", 0, 4_000)).unwrap();
    assert_eq!(p.tracks.main.clips[0].id, "c1");

    let err = p.add_clip(clip("c3", "main", 2_000, 4_000)).unwrap_err();
    assert!(matches!(err, ValidationError::OverlapsExistingClip { .. }));
}

#[test]
fn rejects_bad_clip_values() {
    let mut p = test_project();
    assert_eq!(
        p.add_clip(clip("z", "main", 0, 0)).unwrap_err(),
        ValidationError::NonPositiveDuration
    );
    let mut bad = clip("b", "main", 0, 4_000);
    bad.speed = 0.0;
    assert_eq!(p.add_clip(bad).unwrap_err(), ValidationError::InvalidSpeed);
    let mut bad_fade = clip("f", "main", 0, 4_000);
    bad_fade.fade_in = MediaTime::from_ticks(-1);
    assert_eq!(
        p.add_clip(bad_fade).unwrap_err(),
        ValidationError::InvalidFade
    );
}

#[test]
fn accepts_fades_and_validates_project() {
    let mut p = test_project();
    let mut c = clip("a", "main", 0, 4_000);
    c.fade_in = MediaTime::from_ticks(500);
    c.fade_out = MediaTime::from_ticks(1_000);
    p.add_clip(c).unwrap();
    assert_eq!(p.validate(), Ok(()));
}

#[test]
fn duration_is_max_clip_end() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap();
    assert_eq!(p.duration().as_ticks(), 12_000);
}

#[test]
fn remove_clip() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    let removed = p.tracks.main.remove_clip("a").unwrap();
    assert_eq!(removed.id, "a");
    assert!(p.tracks.main.clips.is_empty());
}

#[test]
fn move_clip_rejects_overlap() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap();
    p.move_clip("main", "b", MediaTime::from_ticks(4_000))
        .unwrap();
    assert_eq!(p.tracks.main.clips[1].start, MediaTime::from_ticks(4_000));
    let err = p
        .move_clip("main", "b", MediaTime::from_ticks(2_000))
        .unwrap_err();
    assert!(matches!(err, ValidationError::OverlapsExistingClip { .. }));
}

#[test]
fn trim_edges_adjust_source_in() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
    p.trim_clip_start("main", "a", MediaTime::from_ticks(2_000))
        .unwrap();
    let c = &p.tracks.main.clips[0];
    assert_eq!(c.start.as_ticks(), 2_000);
    assert_eq!(c.duration.as_ticks(), 6_000);
    assert_eq!(c.source_in.as_ticks(), 2_000);

    p.trim_clip_end("main", "a", MediaTime::from_ticks(6_000))
        .unwrap();
    let c = &p.tracks.main.clips[0];
    assert_eq!(c.duration.as_ticks(), 4_000);
}

#[test]
fn split_clip_creates_two_halves() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
    p.split_clip("main", "a", MediaTime::from_ticks(3_000), "b")
        .unwrap();
    assert_eq!(p.tracks.main.clips.len(), 2);
    let (first, second) = (&p.tracks.main.clips[0], &p.tracks.main.clips[1]);
    assert_eq!(
        (first.start.as_ticks(), first.duration.as_ticks()),
        (0, 3_000)
    );
    assert_eq!(
        (second.start.as_ticks(), second.duration.as_ticks()),
        (3_000, 5_000)
    );
    assert_eq!(second.source_in.as_ticks(), 3_000);
}

#[test]
fn trim_and_split_scale_source_in_by_speed() {
    let mut p = test_project();
    let mut c = clip("a", "main", 0, 8_000);
    c.speed = 2.0;
    p.add_clip(c).unwrap();
    p.trim_clip_start("main", "a", MediaTime::from_ticks(2_000))
        .unwrap();
    assert_eq!(p.tracks.main.clips[0].source_in.as_ticks(), 4_000);
    p.split_clip("main", "a", MediaTime::from_ticks(5_000), "b")
        .unwrap();
    // Cut at timeline delta 3_000 from (new) start at speed 2 -> +6_000.
    assert_eq!(p.tracks.main.clips[1].source_in.as_ticks(), 10_000);
}

#[test]
fn split_rebases_keyframes_and_time_map_keys() {
    let mut p = test_project();
    let mut c = clip("a", "main", 0, 8_000);
    c.keyframes = vec![
        Keyframe {
            id: "k1".to_string(),
            prop: AnimProp::Opacity,
            time: MediaTime::from_ticks(1_000),
            value: 0.5,
            easing: Easing::Linear,
        },
        Keyframe {
            id: "k2".to_string(),
            prop: AnimProp::Opacity,
            time: MediaTime::from_ticks(7_000),
            value: 1.0,
            easing: Easing::Linear,
        },
    ];
    c.time_map.speed_keys = vec![crate::motion::SpeedKey {
        id: "s1".to_string(),
        time: MediaTime::from_ticks(7_000),
        speed: 2.0,
    }];
    p.add_clip(c).unwrap();
    // Previously: second half kept key at 7000 with duration 5000 ->
    // invalid, and the first half was already applied (tail lost).
    p.split_clip("main", "a", MediaTime::from_ticks(3_000), "b")
        .unwrap();
    let (first, second) = (&p.tracks.main.clips[0], &p.tracks.main.clips[1]);
    assert_eq!(
        first
            .keyframes
            .iter()
            .map(|k| k.time.as_ticks())
            .collect::<Vec<_>>(),
        vec![1_000]
    );
    assert_eq!(
        second
            .keyframes
            .iter()
            .map(|k| k.time.as_ticks())
            .collect::<Vec<_>>(),
        vec![4_000]
    );
    assert_eq!(second.time_map.speed_keys[0].time.as_ticks(), 4_000);
    assert_eq!(p.validate(), Ok(()));
}

#[test]
fn failed_split_leaves_original_clip_untouched() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
    p.set_track_flags("main", None, Some(true), None, None)
        .unwrap();
    let err = p
        .split_clip("main", "a", MediaTime::from_ticks(3_000), "b")
        .unwrap_err();
    assert!(matches!(err, ValidationError::TrackLocked { .. }));
    assert_eq!(p.tracks.main.clips.len(), 1);
    assert_eq!(p.tracks.main.clips[0].duration.as_ticks(), 8_000);
}

#[test]
fn move_clip_to_track_video_lanes() {
    let mut p = test_project();
    p.add_track("ov1", TrackKind::Overlay, "Overlay").unwrap();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    p.move_clip_to_track("main", "a", "ov1", None).unwrap();
    assert!(p.tracks.main.clips.is_empty());
    assert_eq!(p.tracks.overlay[0].clips[0].id, "a");
    assert_eq!(p.tracks.overlay[0].clips[0].track_id, "ov1");
}

#[test]
fn move_clip_to_track_rejects_audio_mixing() {
    let mut p = test_project();
    p.add_track("au1", TrackKind::Audio, "Audio").unwrap();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    let err = p.move_clip_to_track("main", "a", "au1", None).unwrap_err();
    assert!(matches!(err, ValidationError::IncompatibleTrack { .. }));
    // Source lane untouched on failure.
    assert_eq!(p.tracks.main.clips.len(), 1);
}

#[test]
fn full_validation_matrix() {
    // Valid baseline.
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    assert_eq!(p.validate(), Ok(()));

    // Bad clip name.
    let mut bad = test_project();
    let mut c = clip("a", "main", 0, 4_000);
    c.name = "  ".to_string();
    bad.tracks.main.clips.push(c);
    assert_eq!(
        bad.validate().unwrap_err(),
        ValidationError::InvalidClipName
    );

    // Bad source_in.
    let mut bad = test_project();
    let mut c = clip("a", "main", 0, 4_000);
    c.source_in = MediaTime::from_ticks(-1);
    bad.tracks.main.clips.push(c);
    assert_eq!(
        bad.validate().unwrap_err(),
        ValidationError::InvalidSourceIn
    );

    // Duplicate clip ids across lanes.
    let mut bad = test_project();
    bad.add_track("ov1", TrackKind::Overlay, "Ov").unwrap();
    bad.add_clip(clip("dup", "main", 0, 4_000)).unwrap();
    bad.add_clip(clip("dup", "ov1", 0, 4_000)).unwrap();
    assert!(matches!(
        bad.validate().unwrap_err(),
        ValidationError::DuplicateId { .. }
    ));

    // Overlap.
    let mut bad = test_project();
    bad.tracks.main.clips.push(clip("a", "main", 0, 4_000));
    bad.tracks.main.clips.push(clip("b", "main", 2_000, 4_000));
    assert!(matches!(
        bad.validate().unwrap_err(),
        ValidationError::OverlapsExistingClip { .. }
    ));

    // Bad keyframe value.
    let mut bad = test_project();
    let mut c = clip("a", "main", 0, 4_000);
    c.keyframes.push(crate::motion::Keyframe {
        id: "k".to_string(),
        prop: crate::motion::AnimProp::Opacity,
        time: MediaTime::from_ticks(0),
        value: 5.0,
        easing: crate::motion::Easing::Linear,
    });
    bad.tracks.main.clips.push(c);
    assert_eq!(
        bad.validate().unwrap_err(),
        ValidationError::InvalidKeyframe
    );

    // Bad effect amount.
    let mut bad = test_project();
    let mut c = clip("a", "main", 0, 4_000);
    c.effects.push(crate::effects::Effect {
        id: "e".to_string(),
        effect_type: crate::effects::EffectType::Blur,
        amount: 999.0,
        opacity: None,
        mask: None,
        params: None,
    });
    bad.tracks.main.clips.push(c);
    assert_eq!(bad.validate().unwrap_err(), ValidationError::InvalidEffect);

    // Bad caption range.
    let mut bad = test_project();
    bad.captions.push(crate::captions::CaptionCue {
        id: "c".to_string(),
        start: MediaTime::from_ticks(10),
        end: MediaTime::from_ticks(5),
        text: "x".to_string(),
    });
    assert_eq!(bad.validate().unwrap_err(), ValidationError::InvalidCaption);

    // Bad background.
    let mut bad = test_project();
    bad.background = Some(Background::Color("red".to_string()));
    assert_eq!(
        bad.validate().unwrap_err(),
        ValidationError::InvalidBackground
    );

    // Bad fps / canvas / project id.
    let mut bad = test_project();
    // NOTE: FrameRate::new(0,0) falls back to 30fps by design, so force
    // a raw zero struct to exercise the validator.
    bad.fps = FrameRate {
        numerator: 0,
        denominator: 1,
    };
    assert_eq!(bad.validate().unwrap_err(), ValidationError::InvalidFps);

    let mut bad = test_project();
    bad.width = 0;
    assert_eq!(
        bad.validate().unwrap_err(),
        ValidationError::InvalidCanvasSize
    );

    let mut bad = test_project();
    bad.id = "  ".to_string();
    assert_eq!(
        bad.validate().unwrap_err(),
        ValidationError::InvalidProjectId
    );

    // Duplicate track ids.
    let mut bad = test_project();
    bad.add_track("ov1", TrackKind::Overlay, "Ov").unwrap();
    bad.tracks
        .audio
        .push(Track::new("ov1", TrackKind::Audio, "Au"));
    assert!(matches!(
        bad.validate().unwrap_err(),
        ValidationError::DuplicateId { .. }
    ));
}

#[test]
fn rejects_duplicate_track_ids_on_add() {
    let mut p = test_project();
    p.add_track("ov1", TrackKind::Overlay, "Ov").unwrap();
    assert!(matches!(
        p.add_track("ov1", TrackKind::Overlay, "Dup").unwrap_err(),
        ValidationError::DuplicateId { .. }
    ));
}

#[test]
fn split_duplicate_second_id_is_duplicate_error() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 8_000)).unwrap();
    let err = p
        .split_clip("main", "a", MediaTime::from_ticks(3_000), "a")
        .unwrap_err();
    assert!(matches!(err, ValidationError::DuplicateId { .. }));
}

#[test]
fn locked_tracks_reject_clip_mutations() {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    p.set_track_flags("main", None, Some(true), None, None)
        .unwrap();
    assert!(matches!(
        p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    assert!(matches!(
        p.move_clip("main", "a", MediaTime::from_ticks(8_000))
            .unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    assert!(matches!(
        p.trim_clip_end("main", "a", MediaTime::from_ticks(2_000))
            .unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    assert!(matches!(
        p.split_clip("main", "a", MediaTime::from_ticks(2_000), "b")
            .unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    assert!(matches!(
        p.remove_clip("main", "a").unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    // The failed mutations left the lane untouched.
    assert_eq!(p.tracks.main.clips.len(), 1);
    // Unlocking restores editing.
    p.set_track_flags("main", None, Some(false), None, None)
        .unwrap();
    p.move_clip("main", "a", MediaTime::from_ticks(8_000))
        .unwrap();
}

#[test]
fn track_crud_rename_reorder_flags() {
    let mut p = test_project();
    p.add_track("ov1", TrackKind::Overlay, "One").unwrap();
    p.add_track("ov2", TrackKind::Overlay, "Two").unwrap();
    p.rename_track("ov1", "Uno").unwrap();
    assert_eq!(p.tracks.overlay[0].name, "Uno");
    assert_eq!(
        p.rename_track("ov1", "  ").unwrap_err(),
        ValidationError::EmptyTrackName
    );
    p.move_track("ov1", 1).unwrap();
    assert_eq!(p.tracks.overlay[0].id, "ov2");
    assert_eq!(p.tracks.overlay[1].id, "ov1");
    p.set_track_flags("ov1", Some(true), Some(true), Some(false), Some(true))
        .unwrap();
    let ov1 = &p.tracks.overlay[1];
    assert!(ov1.muted && ov1.locked && !ov1.visible && ov1.solo);
    assert_eq!(
        p.remove_track("main").unwrap_err(),
        ValidationError::InvalidTrack
    );
    p.remove_track("ov2").unwrap();
    assert_eq!(p.tracks.overlay.len(), 1);
    // Locked lanes refuse removal (clips would be destroyed).
    assert!(matches!(
        p.remove_track("ov1").unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    p.set_track_flags("ov1", None, Some(false), None, None)
        .unwrap();
    p.remove_track("ov1").unwrap();
    assert!(p.tracks.overlay.is_empty());
}

#[test]
fn validate_accepts_track_flag_states() {
    let mut p = test_project();
    p.add_track("au1", TrackKind::Audio, "Audio").unwrap();
    p.set_track_flags("au1", Some(true), None, None, Some(true))
        .unwrap();
    assert_eq!(p.validate(), Ok(()));
}

#[test]
fn marker_crud_and_validation() {
    let mut p = test_project();
    p.add_marker("m1", MediaTime::from_ticks(4_000), Some("Intro"))
        .unwrap();
    p.add_marker("m2", MediaTime::from_ticks(8_000), None::<String>)
        .unwrap();
    assert_eq!(p.markers[1].name, "Marker 2");
    assert_eq!(p.validate(), Ok(()));
    assert!(matches!(
        p.add_marker("m1", MediaTime::ZERO, None::<String>)
            .unwrap_err(),
        ValidationError::DuplicateId { .. }
    ));
    assert_eq!(
        p.add_marker("m3", MediaTime::from_ticks(-1), None::<String>)
            .unwrap_err(),
        ValidationError::InvalidMarker
    );
    p.rename_marker("m1", "Start").unwrap();
    assert_eq!(p.markers[0].name, "Start");
    assert_eq!(
        p.rename_marker("m1", "  ").unwrap_err(),
        ValidationError::InvalidMarker
    );
    // A rejected rename must not leave the marker with the bad name.
    assert_eq!(p.markers[0].name, "Start");
    assert_eq!(
        p.rename_marker("ghost", "x").unwrap_err(),
        ValidationError::InvalidMarker
    );
    p.remove_marker("m1").unwrap();
    assert_eq!(p.markers.len(), 1);
    assert_eq!(
        p.remove_marker("ghost").unwrap_err(),
        ValidationError::InvalidMarker
    );
}

fn ripple_lane() -> Project {
    let mut p = test_project();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    p.add_clip(clip("b", "main", 8_000, 4_000)).unwrap();
    p.add_clip(clip("c", "main", 16_000, 4_000)).unwrap();
    p
}

#[test]
fn ripple_delete_closes_the_gap() {
    let mut p = ripple_lane();
    p.ripple_delete("main", "a").unwrap();
    let starts: Vec<i64> = p
        .tracks
        .main
        .clips
        .iter()
        .map(|c| c.start.as_ticks())
        .collect();
    assert_eq!(starts, vec![4_000, 12_000]);
    // Boundary: deleting the last clip shifts nothing.
    p.ripple_delete("main", "c").unwrap();
    assert_eq!(p.tracks.main.clips.len(), 1);
    assert_eq!(p.validate(), Ok(()));
}

#[test]
fn ripple_trims_shift_downstream() {
    let mut p = ripple_lane();
    // Extend b's end to 14_000: c shifts right by 2_000.
    p.ripple_trim_end("main", "b", MediaTime::from_ticks(14_000))
        .unwrap();
    let starts: Vec<i64> = p
        .tracks
        .main
        .clips
        .iter()
        .map(|c| c.start.as_ticks())
        .collect();
    assert_eq!(starts, vec![0, 8_000, 18_000]);
    assert_eq!(p.tracks.main.clips[1].duration.as_ticks(), 6_000);
    // Shorten a's head to 2_000: timeline start stays, source shifts,
    // downstream pulls left.
    p.ripple_trim_start("main", "a", MediaTime::from_ticks(2_000))
        .unwrap();
    let a = &p.tracks.main.clips[0];
    assert_eq!(
        (
            a.start.as_ticks(),
            a.duration.as_ticks(),
            a.source_in.as_ticks()
        ),
        (0, 2_000, 2_000)
    );
    let starts: Vec<i64> = p
        .tracks
        .main
        .clips
        .iter()
        .map(|c| c.start.as_ticks())
        .collect();
    // Uniform ripple: every downstream clip pulls left by exactly the
    // 2_000 trim delta (b 8_000→6_000, c 18_000→16_000).
    assert_eq!(starts, vec![0, 6_000, 16_000]);
    assert_eq!(p.validate(), Ok(()));
    // Zero-duration trims are rejected.
    assert_eq!(
        p.ripple_trim_end("main", "b", MediaTime::from_ticks(6_000))
            .unwrap_err(),
        ValidationError::NonPositiveDuration
    );
}

#[test]
fn roll_moves_the_shared_boundary() {
    let mut p = ripple_lane();
    // Give b source headroom first: leftward rolls consume right source.
    p.slip_clip("main", "b", 4_000).unwrap();
    // a is [0,4000), b starts at 8000: roll the boundary to 6000.
    p.roll_edit("main", "a", MediaTime::from_ticks(6_000))
        .unwrap();
    let (a, b) = (&p.tracks.main.clips[0], &p.tracks.main.clips[1]);
    assert_eq!((a.start.as_ticks(), a.duration.as_ticks()), (0, 6_000));
    assert_eq!((b.start.as_ticks(), b.duration.as_ticks()), (6_000, 6_000));
    assert_eq!(b.source_in.as_ticks(), 2_000);
    // Outer bounds preserved: c untouched, lane still valid.
    assert_eq!(p.tracks.main.clips[2].start.as_ticks(), 16_000);
    assert_eq!(p.validate(), Ok(()));
    // Collapsing either side is rejected.
    assert_eq!(
        p.roll_edit("main", "a", MediaTime::from_ticks(0))
            .unwrap_err(),
        ValidationError::NonPositiveDuration
    );
    assert_eq!(
        p.roll_edit("main", "a", MediaTime::from_ticks(12_000))
            .unwrap_err(),
        ValidationError::NonPositiveDuration
    );
    // No following clip: clear error, nothing applied.
    assert!(matches!(
        p.roll_edit("main", "c", MediaTime::from_ticks(18_000))
            .unwrap_err(),
        ValidationError::ClipNotFound { .. }
    ));
}

#[test]
fn slip_shifts_source_only() {
    let mut p = ripple_lane();
    p.slip_clip("main", "b", 1_000).unwrap();
    let b = &p.tracks.main.clips[1];
    assert_eq!((b.start.as_ticks(), b.duration.as_ticks()), (8_000, 4_000));
    assert_eq!(b.source_in.as_ticks(), 1_000);
    assert_eq!(p.validate(), Ok(()));
    assert_eq!(
        p.slip_clip("main", "b", -2_000).unwrap_err(),
        ValidationError::InvalidSourceIn
    );
    // Timeline untouched by the failed slip.
    assert_eq!(p.tracks.main.clips[1].source_in.as_ticks(), 1_000);
}

#[test]
fn slide_compensates_neighbors() {
    let mut p = Project::new("p1", "Slide", 1920, 1080, FrameRate::fps30(), "main").unwrap();
    p.add_clip(clip("a", "main", 0, 4_000)).unwrap();
    p.add_clip(clip("b", "main", 4_000, 4_000)).unwrap();
    p.add_clip(clip("c", "main", 8_000, 4_000)).unwrap();
    p.slide_clip("main", "b", 1_000).unwrap();
    let (a, b, c) = (
        &p.tracks.main.clips[0],
        &p.tracks.main.clips[1],
        &p.tracks.main.clips[2],
    );
    assert_eq!((a.start.as_ticks(), a.duration.as_ticks()), (0, 5_000));
    assert_eq!(
        (
            b.start.as_ticks(),
            b.duration.as_ticks(),
            b.source_in.as_ticks()
        ),
        (5_000, 4_000, 1_000)
    );
    assert_eq!(
        (
            c.start.as_ticks(),
            c.duration.as_ticks(),
            c.source_in.as_ticks()
        ),
        (9_000, 3_000, 1_000)
    );
    assert_eq!(p.validate(), Ok(()));
    // Gaps make compensation ambiguous: rejected.
    let mut gapped = ripple_lane();
    assert!(matches!(
        gapped.slide_clip("main", "b", 500).unwrap_err(),
        ValidationError::ClipNotFound { .. }
    ));
    // Collapsing a neighbor is rejected.
    assert_eq!(
        p.slide_clip("main", "b", 3_000).unwrap_err(),
        ValidationError::NonPositiveDuration
    );
}

#[test]
fn advanced_ops_respect_locks() {
    let mut p = ripple_lane();
    p.set_track_flags("main", None, Some(true), None, None)
        .unwrap();
    assert!(matches!(
        p.ripple_delete("main", "a").unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    assert!(matches!(
        p.slip_clip("main", "a", 100).unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
    assert!(matches!(
        p.roll_edit("main", "a", MediaTime::from_ticks(2_000))
            .unwrap_err(),
        ValidationError::TrackLocked { .. }
    ));
}

#[test]
fn mission25_advanced_kinds_validate_in_docs() {
    use crate::advanced::{
        AdjustmentContent, CompoundChild, CompoundContent, MotionTrack, MulticamAngle,
        MulticamContent, TrackSample, TrackSource,
    };
    use crate::effects::{Effect, EffectType};

    let mut p = test_project();
    let main_id = p.tracks.main.id.clone();
    // Compound container with two nested leaves.
    let mut nest = clip("nest", &main_id, 0, 8_000);
    nest.source_in = MediaTime::ZERO;
    nest.compound = Some(CompoundContent {
        clips: vec![
            CompoundChild {
                id: "n1".to_string(),
                name: "n1".to_string(),
                start: MediaTime::ZERO,
                duration: MediaTime::from_ticks(4_000),
                source_in: MediaTime::ZERO,
                speed: 1.0,
                volume: 1.0,
                asset_id: None,
            },
            CompoundChild {
                id: "n2".to_string(),
                name: "n2".to_string(),
                start: MediaTime::from_ticks(4_000),
                duration: MediaTime::from_ticks(4_000),
                source_in: MediaTime::ZERO,
                speed: 1.0,
                volume: 1.0,
                asset_id: None,
            },
        ],
    });
    p.tracks.main.add_clip(nest).unwrap();
    assert_eq!(p.validate(), Ok(()));
    // Render fields on the container are rejected.
    let mut bad = clip("bad", &main_id, 8_000, 4_000);
    bad.compound = Some(CompoundContent {
        clips: vec![CompoundChild {
            id: "k".to_string(),
            name: "k".to_string(),
            start: MediaTime::ZERO,
            duration: MediaTime::from_ticks(4_000),
            source_in: MediaTime::ZERO,
            speed: 1.0,
            volume: 1.0,
            asset_id: None,
        }],
    });
    bad.asset_id = Some("poster".to_string());
    assert!(matches!(
        p.tracks.main.add_clip(bad).unwrap_err(),
        ValidationError::InvalidCompound { .. }
    ));
    // Adjustment grade stack.
    let mut grade = clip("grade", &main_id, 8_000, 4_000);
    grade.adjustment = Some(AdjustmentContent {
        effects: vec![Effect {
            id: "e1".to_string(),
            effect_type: EffectType::Blur,
            amount: 4.0,
            opacity: None,
            mask: None,
            params: None,
        }],
        strength: Some(0.5),
    });
    p.tracks.main.add_clip(grade).unwrap();
    assert_eq!(p.validate(), Ok(()));
    // Multicam pair with an active angle.
    let mut mc = clip("mc", &main_id, 12_000, 4_000);
    mc.multicam = Some(MulticamContent {
        angles: vec![
            MulticamAngle {
                id: "cam-a".to_string(),
                name: "Cam A".to_string(),
                asset_id: Some("asset-a".to_string()),
                source_in: MediaTime::ZERO,
            },
            MulticamAngle {
                id: "cam-b".to_string(),
                name: "Cam B".to_string(),
                asset_id: Some("asset-b".to_string()),
                source_in: MediaTime::from_ticks(1_000),
            },
        ],
        active_angle_id: "cam-b".to_string(),
    });
    p.tracks.main.add_clip(mc).unwrap();
    assert_eq!(p.validate(), Ok(()));
    // Tracked leaf.
    let mut tracked = clip("tracked", &main_id, 16_000, 4_000);
    tracked.tracking = Some(MotionTrack {
        id: "trk".to_string(),
        name: "Face".to_string(),
        samples: vec![TrackSample {
            time: MediaTime::from_ticks(1_000),
            x: 12.0,
            y: -4.0,
        }],
        source: TrackSource::Manual,
    });
    p.tracks.main.add_clip(tracked).unwrap();
    assert_eq!(p.validate(), Ok(()));
    // Exclusivity across kinds is rejected.
    let mut both = clip("both", &main_id, 20_000, 4_000);
    both.compound = Some(CompoundContent { clips: vec![] });
    both.multicam = Some(MulticamContent {
        angles: vec![],
        active_angle_id: String::new(),
    });
    assert!(matches!(
        p.tracks.main.add_clip(both).unwrap_err(),
        ValidationError::InvalidCompound { .. }
    ));
}

#[test]
fn keyframe_commands_add_move_delete_and_easing() {
    let mut c = clip("k", "main", 0, 120_000);
    let key = Keyframe {
        id: "kf1".to_string(),
        prop: AnimProp::Opacity,
        time: MediaTime::from_ticks(60_000),
        value: 0.5,
        easing: Easing::Linear,
    };
    c.add_keyframe(key.clone()).unwrap();
    // Duplicate id + out-of-range value are rejected.
    assert!(c.add_keyframe(key).is_err());
    let mut bad = Keyframe {
        id: "kf2".to_string(),
        prop: AnimProp::Opacity,
        time: MediaTime::from_ticks(10),
        value: 2.0,
        easing: Easing::Linear,
    };
    assert!(matches!(
        c.add_keyframe(bad.clone()),
        Err(ValidationError::InvalidKeyframe)
    ));
    // Bezier x outside 0..=1 rejected; valid Bezier accepted.
    bad.value = 0.5;
    bad.easing = Easing::Bezier {
        x1: 1.5,
        y1: 0.0,
        x2: 0.5,
        y2: 1.0,
    };
    assert!(c.add_keyframe(bad).is_err());
    assert_eq!(
        c.keyframe_index_at(AnimProp::Opacity, MediaTime::from_ticks(60_000)),
        Some(0)
    );
    c.set_keyframe_easing(
        "kf1",
        Easing::Bezier {
            x1: 0.42,
            y1: 0.0,
            x2: 0.58,
            y2: 1.0,
        },
    )
    .unwrap();
    c.move_keyframe("kf1", MediaTime::from_ticks(30_000), 0.25)
        .unwrap();
    assert_eq!(c.keyframes[0].time.as_ticks(), 30_000);
    assert!((c.keyframes[0].value - 0.25).abs() < f32::EPSILON);
    assert!(
        c.move_keyframe("kf1", MediaTime::from_ticks(999_999), 0.5)
            .is_err()
    );
    c.delete_keyframe("kf1").unwrap();
    assert!(c.keyframes.is_empty());
    assert!(c.delete_keyframe("kf1").is_err());
}

#[test]
fn link_groups_and_color_labels() {
    let mut p = test_project();
    let main_id = p.tracks.main.id.clone();
    let audio = Track::new("aud", TrackKind::Audio, "Audio 1");
    let audio_id = audio.id.clone();
    p.tracks.audio.push(audio);
    p.tracks
        .main
        .add_clip(clip("v1", &main_id, 0, 120_000))
        .unwrap();
    p.tracks.audio[0]
        .add_clip(clip("a1", &audio_id, 60_000, 120_000))
        .unwrap();
    // Unlinked by default: no members, zero offset.
    assert!(p.linked_clips(&main_id, "v1").is_empty());
    assert_eq!(p.link_sync_offset_ticks(&main_id, "v1"), 0);
    p.set_clip_link_group(&main_id, "v1", Some("g1".to_string()))
        .unwrap();
    p.set_clip_link_group(&audio_id, "a1", Some("g1".to_string()))
        .unwrap();
    assert_eq!(p.linked_clips(&main_id, "v1").len(), 2);
    assert_eq!(p.link_sync_offset_ticks(&audio_id, "a1"), 60_000);
    assert_eq!(p.link_sync_offset_ticks(&main_id, "v1"), 0);
    assert!(
        p.set_clip_link_group(&main_id, "v1", Some(" ".to_string()))
            .is_err()
    );
    p.set_clip_link_group(&main_id, "v1", None).unwrap();
    assert_eq!(p.linked_clips(&audio_id, "a1").len(), 1);
    // Color labels: known set only.
    p.set_clip_color_label(&main_id, "v1", Some("blue".to_string()))
        .unwrap();
    assert!(matches!(
        p.set_clip_color_label(&main_id, "v1", Some("neon".to_string())),
        Err(ValidationError::InvalidColorLabel)
    ));
    assert_eq!(p.validate(), Ok(()));
}

#[test]
fn marker_next_prev_navigation() {
    let mut p = test_project();
    p.add_marker("m2", MediaTime::from_ticks(200_000), Some("B"))
        .unwrap();
    p.add_marker("m1", MediaTime::from_ticks(100_000), Some("A"))
        .unwrap();
    p.add_marker("m3", MediaTime::from_ticks(300_000), Some("C"))
        .unwrap();
    let at = |t: i64| MediaTime::from_ticks(t);
    assert_eq!(p.next_marker(at(0)).map(|m| m.id.as_str()), Some("m1"));
    assert_eq!(
        p.next_marker(at(100_000)).map(|m| m.id.as_str()),
        Some("m2")
    );
    assert!(p.next_marker(at(300_000)).is_none());
    assert_eq!(
        p.prev_marker(at(300_000)).map(|m| m.id.as_str()),
        Some("m2")
    );
    assert!(p.prev_marker(at(100_000)).is_none());
}
