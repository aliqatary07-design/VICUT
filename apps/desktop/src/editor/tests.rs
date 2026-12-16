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
    cx.new(|cx| EditorState::with_demo(cx))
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
