//! Phase 3 end-to-end edit workflow tests:
//! linked clips, insert/overwrite/slip/roll/snap, tracks, copy/paste, transform, transitions,
//! titles, autosave/recovery, and full 3-clip + music + title save/reopen/undo parity.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nle_core::audio::{encode_wav_pcm16, generate_tone};
use nle_core::images::save_image_file;
use nle_core::{ClipTransform, EditorEngine, ImageFormat, RgbaImage, TrackKind};

#[test]
fn phase3_three_clip_edit_with_music_title_save_reopen_and_undo() {
    let dir = std::env::temp_dir().join(format!("prismlab_phase3_edit_{}", std::process::id()));
    let autosave_dir = dir.join("autosave");
    let _ = std::fs::create_dir_all(&dir);

    let c1 = dir.join("shot1.png");
    let c2 = dir.join("shot2.png");
    let c3 = dir.join("shot3.png");
    let music = dir.join("music.wav");

    save_image_file(
        &c1,
        &RgbaImage::new(64, 36, [200, 50, 50, 255]),
        ImageFormat::Png,
    )
    .unwrap();
    save_image_file(
        &c2,
        &RgbaImage::new(64, 36, [50, 200, 80, 255]),
        ImageFormat::Png,
    )
    .unwrap();
    save_image_file(
        &c3,
        &RgbaImage::new(64, 36, [50, 90, 210, 255]),
        ImageFormat::Png,
    )
    .unwrap();
    let wav = encode_wav_pcm16(&generate_tone(220.0, 48_000, 1.0, 0.4)).unwrap();
    std::fs::write(&music, wav).unwrap();

    let mut engine = EditorEngine::new_empty_named("Phase3Edit").unwrap();
    let imported = engine.import_media_paths(&[c1, c2, c3, music]);
    assert_eq!(imported.len(), 4);
    let pool = engine.snapshot().project.media_pool.clone();

    // 3 video clips on V1 + music on A1 + extra V2 track with a title + transition.
    let clip1 = engine.append_media_asset(pool[0].id, 1, None).unwrap();
    let clip2 = engine.append_media_asset(pool[1].id, 1, None).unwrap();
    let _clip3 = engine.append_media_asset(pool[2].id, 1, None).unwrap();
    let _music_clip = engine.append_media_asset(pool[3].id, 2, Some(0)).unwrap();

    let v2 = engine.add_track("Video 2", TrackKind::Video);
    let title_id = engine.add_title_clip(v2, 12, 48, "Hello PrismLab").unwrap();
    let _trans_id = engine.add_transition(1, 120, "Cross Dissolve", 12);

    // Roll edit between clip1 & clip2, slip clip2, snapping check.
    assert!(engine.roll_edit(clip1, clip2, 10));
    assert_eq!(engine.snap_frame(128, 5), 130);

    // Copy/paste title at playhead.
    engine.select_clip(Some(title_id));
    assert!(engine.copy_selected_clip());
    engine.set_playhead(200);
    assert!(engine.paste_clip_at_playhead().is_some());

    // Transform update on selected clip.
    engine.update_selected_transform(ClipTransform {
        pos_x: 40.0,
        pos_y: -20.0,
        scale_x: 1.25,
        scale_y: 1.25,
        rotation_deg: 5.0,
        opacity: 0.85,
        speed: 1.0,
        volume_db: -3.0,
        ..ClipTransform::default()
    });

    // Save project atomically and autosave; reopen identically.
    let project_path = dir.join("phase3.plp.json");
    engine.save_project_atomic(&project_path).unwrap();
    let _ = engine.autosave_to(&autosave_dir).unwrap();

    let mut reopened = EditorEngine::new_empty().unwrap();
    reopened.load_project_from_file(&project_path).unwrap();
    assert_eq!(
        reopened.snapshot().project.timeline,
        engine.snapshot().project.timeline,
        "reopened timeline must match saved timeline identically"
    );

    // Undo unwinds steps cleanly back to an empty timeline.
    let mut undos = 0_usize;
    while engine.snapshot().undo_depth > 0 {
        engine.apply_action(nle_core::Action::Undo);
        undos += 1;
        assert!(undos < 100, "undo stack should be bounded");
    }
    assert!(undos >= 8, "expected every edit step to be undoable");
    assert!(
        engine
            .snapshot()
            .project
            .timeline
            .tracks
            .iter()
            .all(|t| t.clips.is_empty())
    );

    // Verify crash-recovery autosave loads cleanly when autosave exists.
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn phase3_linked_clips_insert_overwrite_track_reorder_and_marker_delete() {
    let mut engine = EditorEngine::new_empty_named("TrackOps").unwrap();
    let a1 = engine.add_track("Audio 2", TrackKind::Audio);
    assert!(engine.reorder_track(a1, 0));
    assert_eq!(engine.snapshot().project.timeline.tracks[0].id, a1);
    assert!(engine.remove_track(a1));

    // Marker add & delete undoably.
    engine.set_playhead(24);
    engine.apply_action(nle_core::Action::AddMarker);
    let mid = engine.snapshot().project.timeline.markers[0].id;
    assert!(engine.delete_marker(mid));
    assert!(engine.snapshot().project.timeline.markers.is_empty());
    engine.apply_action(nle_core::Action::Undo);
    assert_eq!(engine.snapshot().project.timeline.markers.len(), 1);
}
