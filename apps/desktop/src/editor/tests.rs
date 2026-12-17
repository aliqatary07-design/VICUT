use gpui::{App, Entity};

use super::playback::{AudioAction, audio_action, needed_source_range};
use super::preview_ops::stream_frame_index;
use super::*;

// -- editor fixtures ---------------------------------------------------------
// EditorState owns GPUI entities (the Phase 3 text inputs), so it can only be
// built from a GPUI context. `#[gpui::test]` supplies one; the helpers below
// create a demo editor (optionally with one clip placed) and run the test body
// against it.

fn demo_editor(cx: &mut App) -> Entity<EditorState> {
    cx.new(|cx| EditorState::with_clean_demo(cx))
}

fn clip_editor(cx: &mut App) -> Entity<EditorState> {
    let editor = demo_editor(cx);
    editor.update(cx, |editor, _cx| {
        let dir = std::env::temp_dir();
        let path = dir.join("vicut_editor_test.mp4");
        std::fs::write(&path, [0u8; 16]).unwrap();
        let (assets, failures) = editor.import_paths(&[path]);
        assert!(failures.is_empty());
        assert_eq!(assets.len(), 1);
        editor.add_clip_for_asset(&assets[0].id).expect("place");
    });
    editor
}

fn with_demo_editor<R>(cx: &mut App, body: impl FnOnce(&mut EditorState) -> R) -> R {
    demo_editor(cx).update(cx, |editor, _cx| body(editor))
}

fn with_clip_editor<R>(cx: &mut App, body: impl FnOnce(&mut EditorState) -> R) -> R {
    clip_editor(cx).update(cx, |editor, _cx| body(editor))
}

#[test]
fn forward_ticks_inside_chunk_never_restart_audio() {
    // Buffered chunk [0, 600_000);
    // prefetch zone starts at chunk_end - 240_000 (2s) = 360_000.
    // Normal forward playback ticks must be AudioAction::None so the
    // ticker never re-decodes or bumps the generation mid-playback.
    for playhead in [0, 1_200, 30_000, 120_000, 359_999] {
        assert_eq!(
            audio_action(playhead, 0, 600_000, false, false),
            AudioAction::None,
            "forward tick at {playhead} must not restart audio"
        );
    }
    // Near the end: prefetch exactly once, then quiet while pending.
    assert_eq!(
        audio_action(360_000, 0, 600_000, false, false),
        AudioAction::PrefetchNext
    );
    assert_eq!(
        audio_action(599_999, 0, 600_000, false, true),
        AudioAction::None,
        "no second prefetch while one is in flight"
    );
    // Outside the chunk (seek/edit/loop wrap): fresh chunk, unless a
    // decode is already in flight (no storm).
    assert_eq!(
        audio_action(600_000, 0, 600_000, false, false),
        AudioAction::StartChunk
    );
    assert_eq!(
        audio_action(700_000, 0, 600_000, false, false),
        AudioAction::StartChunk
    );
    assert_eq!(
        audio_action(700_000, 0, 600_000, true, false),
        AudioAction::None,
        "in-flight decode coalesces ticker calls"
    );
    // Nothing buffered yet (MIN window): always start.
    assert_eq!(
        audio_action(0, i64::MIN, i64::MIN, false, false),
        AudioAction::StartChunk
    );
}

#[test]
fn needed_source_range_scales_by_speed_and_window() {
    use std::path::PathBuf as P;
    let seg = AudioMixSegment {
        path: P::from("clip.mp4"),
        timeline_start_ticks: 120_000, // 1s in
        duration_ticks: 240_000,       // 2s long
        source_in_ticks: 60_000,       // starts 0.5s into the file
        speed: 2.0,
        volume: 1.0,
        fade_in_ticks: 0,
        fade_out_ticks: 0,
    };
    // Window [1s, 2s): reads source [60_000, 60_000 + 1s*2) = [60k, 300k).
    let (start, end) = needed_source_range(&[seg.clone()], &P::from("clip.mp4"), 120_000, 240_000);
    assert_eq!((start, end), (60_000, 300_000));
    // Window entirely after the segment: empty range at window start.
    let (start, end) = needed_source_range(&[seg], &P::from("clip.mp4"), 600_000, 720_000);
    assert_eq!(start, end);
}

#[gpui::test]
fn collect_audio_respects_mute_solo_and_missing(cx: &mut App) {
    with_demo_editor(cx, |editor| {
        let dir = std::env::temp_dir();
        let path_a = dir.join("vicut_audio_test_a.mp4");
        let path_b = dir.join("vicut_audio_test_b.mp4");
        std::fs::write(&path_a, [0u8; 16]).unwrap();
        std::fs::write(&path_b, [0u8; 16]).unwrap();
        let (assets, failures) = editor.import_paths(&[path_a.clone(), path_b.clone()]);
        assert!(failures.is_empty());
        assert_eq!(assets.len(), 2);
        // Probing runs asynchronously in the app (bin hydration); there is no
        // probe in this unit test, so mark the fake files as audio-bearing to
        // exercise the mute/solo/missing mix rules below.
        editor.assets[0].has_audio = true;
        editor.assets[1].has_audio = true;
        editor.add_clip_for_asset(&assets[0].id).expect("place a");
        editor.add_clip_for_asset(&assets[1].id).expect("place b");

        // Both clips audible initially.
        let segments = editor.collect_audio_segments();
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].path, path_a);
        assert_eq!(segments[0].timeline_start_ticks, 0);
        assert_eq!(segments[0].volume, 1.0);

        // A missing asset is skipped (clips keep a Missing link).
        editor.assets[1].missing = true;
        let segments = editor.collect_audio_segments();
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].path, path_a);

        // A muted track contributes nothing.
        editor.project.tracks.main.muted = true;
        assert!(editor.collect_audio_segments().is_empty());
        editor.project.tracks.main.muted = false;
        assert_eq!(editor.collect_audio_segments().len(), 1);

        // A soloed (empty) audio lane silences non-solo tracks.
        editor.add_audio_track().expect("add audio track");
        editor.project.tracks.audio[0].solo = true;
        assert!(editor.collect_audio_segments().is_empty());
        editor.project.tracks.audio[0].solo = false;
        assert_eq!(editor.collect_audio_segments().len(), 1);
    });
}

#[gpui::test]
fn place_split_undo_redo(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let clip_id = editor.timeline.selection[0].clone();
        let track_id = editor.project.tracks.main.id.clone();
        editor
            .split_clip_at(&track_id, &clip_id, 300_000)
            .expect("split");
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
        assert!(editor.can_undo());
        assert!(editor.undo());
        assert_eq!(editor.project.tracks.main.clips.len(), 1);
        assert!(editor.can_redo());
        assert!(editor.redo());
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
    });
}

#[gpui::test]
fn relink_clears_missing_and_updates_path(cx: &mut App) {
    with_demo_editor(cx, |editor| {
        let dir = std::env::temp_dir();
        let target = dir.join("vicut_relink_target.mp4");
        std::fs::write(&target, [0u8; 16]).unwrap();
        editor.assets.push(crate::media::DesktopAsset {
            id: "asset_x".to_string(),
            name: "gone.mp4".to_string(),
            kind: crate::media::MediaKind::Video,
            mime_type: "video/mp4".to_string(),
            size_bytes: 0,
            path: dir.join("vicut_gone.mp4"),
            duration_ticks: 120_000,
            width: None,
            height: None,
            fps_num: None,
            fps_den: None,
            has_video: false,
            has_audio: false,
            thumbnail: None,
            waveform: None,
            missing: true,
        });
        editor
            .relink_asset("asset_x", target.clone())
            .expect("relink");
        let asset = &editor.assets[0];
        assert!(!asset.missing, "relinked asset is present");
        assert_eq!(asset.path, target);
        assert_eq!(asset.size_bytes, 16);
        assert_eq!(asset.duration_ticks, 0, "probe state resets for hydration");
        assert!(editor.relink_asset("nope", target.clone()).is_err());
        std::fs::remove_file(&target).ok();
    });
}

#[gpui::test]
fn track_add_remove_and_undo(cx: &mut App) {
    with_demo_editor(cx, |editor| {
        let main_id = editor.project.tracks.main.id.clone();
        assert!(editor.remove_track(&main_id).is_err(), "main track refuses");

        let id = editor.add_overlay_track().expect("add video track");
        assert_eq!(editor.project.tracks.overlay.len(), 1);
        assert_eq!(editor.project.tracks.overlay[0].id, id);

        editor.remove_track(&id).expect("remove video track");
        assert!(editor.project.tracks.overlay.is_empty());

        assert!(editor.undo(), "removal is undoable");
        assert_eq!(editor.project.tracks.overlay.len(), 1);
        assert!(editor.undo(), "addition is undoable");
        assert!(editor.project.tracks.overlay.is_empty());

        let audio_id = editor.add_audio_track().expect("add audio track");
        assert_eq!(editor.project.tracks.audio.len(), 1);
        assert_eq!(editor.project.tracks.audio[0].id, audio_id);
    });
}

#[gpui::test]
fn undo_to_saved_state_clears_dirty(cx: &mut App) {
    with_demo_editor(cx, |editor| {
        assert!(!editor.dirty, "fresh demo starts clean");
        editor.add_overlay_track().expect("edit");
        assert!(editor.dirty, "edit marks dirty");
        assert!(editor.undo());
        assert!(!editor.dirty, "undo back to the saved state clears dirty");
        assert!(editor.redo());
        assert!(editor.dirty, "redo away from the saved state re-dirties");
    });
}

#[gpui::test]
fn inspector_edits_clamp_and_respect_locks(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let clip_id = editor.timeline.selection[0].clone();
        let track_id = editor.project.tracks.main.id.clone();

        editor
            .set_clip_speed(&track_id, &clip_id, 500.0)
            .expect("speed clamps to core max");
        assert_eq!(editor.project.tracks.main.clips[0].speed, 100.0);

        editor
            .set_clip_volume(&track_id, &clip_id, -1.0)
            .expect("volume clamps to zero");
        assert_eq!(editor.project.tracks.main.clips[0].volume, 0.0);

        editor
            .set_clip_fades(&track_id, &clip_id, 99_000_000, -5)
            .expect("fades clamp to duration");
        let clip = &editor.project.tracks.main.clips[0];
        assert_eq!(clip.fade_in.as_ticks(), clip.duration.as_ticks());
        assert_eq!(clip.fade_out.as_ticks(), 0);

        // Locked track: refused, previous value untouched.
        editor
            .set_track_flags(&track_id, None, Some(true), None, None)
            .expect("lock track");
        assert!(editor.set_clip_speed(&track_id, &clip_id, 1.0).is_err());
        assert_eq!(editor.project.tracks.main.clips[0].speed, 100.0);
    });
}

#[gpui::test]
fn failed_op_is_not_journaled(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let history_len = editor.past.len();
        let track_id = editor.project.tracks.main.id.clone();
        // Splitting outside the clip must fail AND leave history untouched.
        assert!(editor.split_clip_at(&track_id, "clip_999", 10).is_err());
        assert_eq!(editor.past.len(), history_len);
    });
}

#[gpui::test]
fn failed_edit_preserves_redo_history(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let clip_id = editor.timeline.selection[0].clone();
        let track_id = editor.project.tracks.main.id.clone();
        editor
            .split_clip_at(&track_id, &clip_id, 300_000)
            .expect("split");
        assert!(editor.undo());
        assert!(editor.can_redo());
        let future_len = editor.future.len();
        // A failing edit (trimming to a zero-length clip) must restore the
        // redo stack its checkpoint cleared, not wipe it.
        assert!(editor.trim_clip_end(&track_id, &clip_id, 0).is_err());
        assert_eq!(editor.future.len(), future_len);
        assert!(editor.can_redo());
        assert!(editor.redo());
        assert_eq!(editor.project.tracks.main.clips.len(), 2);
    });
}

#[gpui::test]
fn open_save_round_trip(cx: &mut App) {
    let editor = clip_editor(cx);
    let json = editor.update(cx, |editor, _cx| editor.to_json());
    let reopened = demo_editor(cx);
    reopened.update(cx, |reopened, _cx| {
        reopened.open_json(&json, None).expect("reopens");
    });
    let (project, duration) = editor.update(cx, |editor, _cx| {
        (editor.project.clone(), editor.duration_ticks())
    });
    let (reopened_project, reopened_duration) = reopened.update(cx, |reopened, _cx| {
        (reopened.project.clone(), reopened.duration_ticks())
    });
    assert_eq!(reopened_project, project);
    assert_eq!(reopened_duration, duration);
}

#[gpui::test]
fn save_replaces_atomically_and_preserves_original_on_invalid(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let dir = std::env::temp_dir().join(format!("vicut_save_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("project.vicut");
        std::fs::write(&path, "ORIGINAL").unwrap();

        // Valid project: save replaces the file and clears dirty.
        editor.dirty = true;
        editor.save_file(&path).expect("save");
        assert!(!editor.dirty);
        assert_ne!(std::fs::read_to_string(&path).unwrap(), "ORIGINAL");

        // Invalid project: save is refused and the file is untouched.
        editor.project.tracks.main.clips[0].name = "  ".to_string();
        editor.dirty = true;
        let err = editor.save_file(&path).unwrap_err();
        assert!(err.contains("invalid project"), "unexpected error: {err}");
        assert!(editor.dirty);
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[gpui::test]
fn transport_stops_at_end(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        editor.seek_to_start();
        editor.toggle_play();
        assert!(editor.playing);
        editor.advance(editor.duration_ticks() + 1);
        assert!(!editor.playing);
        assert_eq!(editor.timeline.playhead_ticks, editor.duration_ticks());
    });
}

#[gpui::test]
fn preview_and_export_agree(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let asset_id = editor.assets[0].id.clone();
        let asset_path = editor.assets[0].path.clone();
        let frame = editor.preview_frame();
        assert_eq!(frame.layers.len(), 1);
        let plan = editor.render_plan();
        assert_eq!(plan.segments.len(), 1);
        // PreviewLayer no longer carries `asset_id`: its Ready status plus the
        // resolved source path is the equivalent identity, and the render plan
        // must name the same asset.
        assert_eq!(
            plan.segments[0].asset_id.as_deref(),
            Some(asset_id.as_str())
        );
        assert_eq!(frame.layers[0].status, LayerStatus::Ready);
        assert_eq!(frame.layers[0].path.as_deref(), Some(asset_path.as_path()));
        assert!(editor.export_edl().starts_with("# VICUT EDL v4"));
    });
}

#[test]
fn stream_frame_index_maps_playhead_time_to_frames() {
    assert_eq!(stream_frame_index(10_000, 10_000, 4_000), 0);
    assert_eq!(stream_frame_index(10_000, 14_000, 4_000), 1);
    assert_eq!(stream_frame_index(10_000, 26_000, 4_000), 4);
    assert_eq!(stream_frame_index(0, 4_004, 4_004), 1);
    // Playhead before the open tick never maps backwards.
    assert_eq!(stream_frame_index(10_000, 0, 4_000), 0);
}

#[gpui::test]
fn place_asset_at_targets_exact_track_and_tick(cx: &mut App) {
    with_demo_editor(cx, |editor| {
        let dir = std::env::temp_dir();
        let path = dir.join("vicut_drop_test.mp4");
        std::fs::write(&path, [0u8; 16]).unwrap();
        let (assets, failures) = editor.import_paths(&[path.clone()]);
        assert!(failures.is_empty());
        let asset_id = assets[0].id.clone();

        let overlay_id = editor.add_overlay_track().expect("overlay");
        let audio_id = editor.add_audio_track().expect("audio");
        let history_before = editor.past.len();

        // Incompatible track kind fails without journaling.
        assert!(
            editor
                .add_clip_for_asset_at(&asset_id, &audio_id, 0)
                .is_err()
        );
        assert_eq!(editor.past.len(), history_before);

        // Compatible track places at exact tick.
        let clip_id = editor
            .add_clip_for_asset_at(&asset_id, &overlay_id, 240_000)
            .expect("place at tick");
        let overlay = editor.project.tracks.find_track(&overlay_id).unwrap();
        assert_eq!(overlay.clips.len(), 1);
        assert_eq!(overlay.clips[0].id, clip_id);
        assert_eq!(overlay.clips[0].start.as_ticks(), 240_000);

        // Overlapping drop on the same track is rejected without journaling.
        let history_after_place = editor.past.len();
        assert!(
            editor
                .add_clip_for_asset_at(&asset_id, &overlay_id, 240_000)
                .is_err()
        );
        assert_eq!(editor.past.len(), history_after_place);

        // Text preset at exact track and tick.
        let text_id = editor
            .insert_text_preset_at(TextPresetKind::Title, &overlay_id, 900_000)
            .expect("insert text at tick");
        let overlay = editor.project.tracks.find_track(&overlay_id).unwrap();
        assert_eq!(overlay.clips.len(), 2);
        assert_eq!(overlay.clips[1].id, text_id);
        assert_eq!(overlay.clips[1].start.as_ticks(), 900_000);
        let _ = std::fs::remove_file(&path);
    });
}

#[gpui::test]
fn stream_candidate_respects_transforms_and_blend(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        editor.playing = true;
        let frame = editor.preview_frame();
        assert!(editor.stream_candidate(&frame).is_some());

        // Non-default transform must bypass the fast stream so scale/crop/rotate render.
        editor.project.tracks.main.clips[0].transform.scale_x = Some(0.5);
        let frame = editor.preview_frame();
        assert!(editor.stream_candidate(&frame).is_none());

        // Reset transform, set blend mode != Normal -> must also bypass fast stream.
        editor.project.tracks.main.clips[0].transform.scale_x = None;
        editor.project.tracks.main.clips[0].transform.blend = vicut_core::BlendMode::Multiply;
        let frame = editor.preview_frame();
        assert!(editor.stream_candidate(&frame).is_none());
    });
}

#[gpui::test]
fn gap_clears_stale_preview_image(cx: &mut App) {
    let editor = clip_editor(cx);
    editor.update(cx, |editor, cx| {
        let buffer = image::ImageBuffer::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        let img = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        editor.preview_image = Some((0, editor.rev, img));

        // Add a second clip later so there is an empty gap between them.
        let asset_id = editor.assets[0].id.clone();
        let main_id = editor.project.tracks.main.id.clone();
        let gap_start = editor.project.tracks.main.clips[0].end().as_ticks() + 120_000;
        editor
            .add_clip_for_asset_at(&asset_id, &main_id, gap_start)
            .expect("second clip");

        // Seek into the empty gap and request decode: stale frame must be cleared.
        editor.seek(gap_start - 60_000);
        editor.request_preview_decode(cx);
        assert!(editor.preview_image.is_none());
        assert_eq!(editor.prev_frames_to_drop.len(), 1);
    });
}

#[gpui::test]
fn capcut_quick_edit_ops_work_and_journal(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let clip_id = editor.project.tracks.main.clips[0].id.clone();
        let orig_end = editor.project.tracks.main.clips[0].end().as_ticks();
        assert!(orig_end >= 480_000);

        // Q: trim left to playhead
        editor.seek(120_000);
        editor.trim_left_to_playhead().expect("trim left");
        assert_eq!(
            editor.project.tracks.main.clips[0].start.as_ticks(),
            120_000
        );

        // W: trim right to playhead
        editor.seek(360_000);
        editor.trim_right_to_playhead().expect("trim right");
        assert_eq!(
            editor.project.tracks.main.clips[0].end().as_ticks(),
            360_000
        );

        // Nudge right & left
        editor.nudge_selected(60_000).expect("nudge right");
        assert_eq!(
            editor.project.tracks.main.clips[0].start.as_ticks(),
            180_000
        );

        // Mute toggle (U)
        editor.toggle_selected_mute().expect("mute");
        assert_eq!(editor.project.tracks.main.clips[0].volume, 0.0);
        editor.toggle_selected_mute().expect("unmute");
        assert_eq!(editor.project.tracks.main.clips[0].volume, 1.0);

        // Speed step ([ / ])
        editor.step_selected_speed(true).expect("speed up");
        assert_eq!(editor.project.tracks.main.clips[0].speed, 1.5);
        editor.step_selected_speed(false).expect("slow down");
        assert_eq!(editor.project.tracks.main.clips[0].speed, 1.0);

        // Clear selection & select at playhead (D) & select all (Ctrl+A)
        editor.clear_selection();
        assert!(editor.timeline.selection.is_empty());
        editor.seek(240_000);
        editor
            .select_clip_at_playhead()
            .expect("select at playhead");
        assert_eq!(editor.timeline.selection, vec![clip_id.clone()]);
        editor.select_all_clips();
        assert_eq!(editor.timeline.selection, vec![clip_id]);

        // Reset transform (Alt+R)
        editor.project.tracks.main.clips[0].transform.x = Some(42.0);
        editor.reset_selected_transform().expect("reset transform");
        assert_eq!(editor.project.tracks.main.clips[0].transform.x, None);

        // Track flag toggle
        editor.toggle_active_track_flag("lock").expect("lock");
        assert!(editor.project.tracks.main.locked);
        editor.toggle_active_track_flag("lock").expect("unlock");
        assert!(!editor.project.tracks.main.locked);
    });
}

#[gpui::test]
fn alt_drag_duplicate_cross_lane_and_nudge_scrub_work(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        let main_id = editor.project.tracks.main.id.clone();
        let clip_id = editor.project.tracks.main.clips[0].id.clone();
        let overlay_id = editor.add_overlay_track().expect("overlay");

        // Alt+Drag duplicate onto overlay at tick 120_000.
        let dup_id = editor
            .duplicate_clip_at(&main_id, &clip_id, &overlay_id, 120_000)
            .expect("duplicate at");
        assert_eq!(editor.project.tracks.main.clips.len(), 1);
        let overlay = editor.project.tracks.find_track(&overlay_id).unwrap();
        assert_eq!(overlay.clips.len(), 1);
        assert_eq!(overlay.clips[0].id, dup_id);
        assert_eq!(overlay.clips[0].start.as_ticks(), 120_000);

        // Cross-lane move back to main track at 900_000.
        editor
            .move_clip_to_track(&overlay_id, &dup_id, &main_id, 900_000)
            .expect("move to main");
        assert!(
            editor
                .project
                .tracks
                .find_track(&overlay_id)
                .unwrap()
                .clips
                .is_empty()
        );
        assert_eq!(editor.project.tracks.main.clips.len(), 2);

        // Scrub wheel nudge on volume.
        let target = crate::editor::ScrubTarget::Volume {
            track: main_id.clone(),
            clip: clip_id.clone(),
        };
        editor.nudge_scrub(&target, -10.0);
        assert!((editor.project.tracks.main.clips[0].volume - 0.95).abs() < 1e-4);
    });
}

#[gpui::test]
fn detach_audio_creates_linked_audio_clip_and_mutes_video(cx: &mut App) {
    with_clip_editor(cx, |editor| {
        editor.assets[0].has_audio = true;
        let main_id = editor.project.tracks.main.id.clone();
        let video_id = editor.project.tracks.main.clips[0].id.clone();
        editor.timeline.select(&video_id);

        let audio_clip_id = editor.detach_audio_from_selected().expect("detach audio");
        assert_eq!(editor.project.tracks.audio.len(), 1);
        assert_eq!(editor.project.tracks.audio[0].clips.len(), 1);
        assert_eq!(editor.project.tracks.audio[0].clips[0].id, audio_clip_id);
        assert_eq!(editor.project.tracks.main.clips[0].volume, 0.0);
        let v_link = editor.project.tracks.main.clips[0].link_group_id.clone();
        let a_link = editor.project.tracks.audio[0].clips[0]
            .link_group_id
            .clone();
        assert!(v_link.is_some());
        assert_eq!(v_link, a_link);

        // Undo restores original video volume and removes detached audio clip.
        assert!(editor.undo());
        assert_eq!(editor.project.tracks.main.clips[0].volume, 1.0);
        assert!(editor.project.tracks.audio.is_empty());
        let _ = main_id;
    });
}
