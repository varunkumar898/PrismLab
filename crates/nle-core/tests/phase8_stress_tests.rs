//! Phase 8 long-project stress test:
//! 100-clip multi-track timeline save/reopen, validation, preview sizing, and waveform timing.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nle_core::images::save_image_file;
use nle_core::{EditorEngine, ImageFormat, RgbaImage, TrackKind, validate_project};
use std::time::Instant;

#[test]
fn phase8_hundred_clip_timeline_save_reopen_and_perf() {
    let dir = std::env::temp_dir().join(format!("prismlab_phase8_stress_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let png_path = dir.join("stress_tile.png");
    save_image_file(
        &png_path,
        &RgbaImage::new(64, 36, [90, 140, 210, 255]),
        ImageFormat::Png,
    )
    .expect("write stress PNG");

    let mut engine = EditorEngine::new_empty_named("Stress100").expect("engine");
    assert_eq!(
        engine
            .import_media_paths(std::slice::from_ref(&png_path))
            .len(),
        1
    );
    let aid = engine.snapshot().project.media_pool[0].id;
    let v2 = engine.add_track("Video 2", TrackKind::Video);

    let build_start = Instant::now();
    for i in 0..100 {
        let track = if i % 2 == 0 { 1 } else { v2 };
        let _ = engine
            .append_media_asset(aid, track, Some(i * 12))
            .expect("append stress clip");
        if i % 10 == 0 {
            engine.set_playhead(i * 12);
            engine.apply_action(nle_core::Action::AddMarker);
        }
    }
    let build_ms = build_start.elapsed().as_millis();

    let proj = dir.join("stress100.plp.json");
    let save_start = Instant::now();
    engine.save_project_atomic(&proj).expect("atomic save");
    let save_ms = save_start.elapsed().as_millis();

    let load_start = Instant::now();
    let mut reopened = EditorEngine::new_empty().expect("reopen engine");
    reopened
        .load_project_from_file(&proj)
        .expect("load project");
    let load_ms = load_start.elapsed().as_millis();

    let snap = reopened.snapshot();
    validate_project(&snap.project).expect("project must stay valid");
    let total_clips: usize = snap
        .project
        .timeline
        .tracks
        .iter()
        .map(|t| t.clips.len())
        .sum();
    assert_eq!(total_clips, 100);
    assert_eq!(snap.project.timeline.markers.len(), 10);

    let (pw, ph) = reopened.preview_dimensions(1920, 1080);
    assert_eq!((pw, ph), (64, 36));
    let preview_start = Instant::now();
    let frame = reopened.preview_frame(pw, ph);
    let preview_ms = preview_start.elapsed().as_millis();
    assert_eq!((frame.width, frame.height), (64, 36));

    eprintln!(
        "phase8 stress (100 clips): build={build_ms}ms save={save_ms}ms load={load_ms}ms preview={preview_ms}ms"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
