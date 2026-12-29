//! Task 1.1 tests: path import (quotes, spaces, non-English names) and real media preview.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nle_core::audio::{encode_wav_pcm16, generate_tone};
use nle_core::images::save_image_file;
use nle_core::{EditorEngine, ImageFormat, RgbaImage, resolve_tool, resolve_tool_in};
use std::path::PathBuf;
use std::process::Command;

/// Verifies `resolve_tool_in` checks env dir, then next to the app executable, then `PATH`.
#[test]
fn resolve_tool_checks_env_then_app_dir_then_path() {
    let root = std::env::temp_dir().join(format!("prismlab_tools_{}", std::process::id()));
    let env_dir = root.join("env");
    let app_dir = root.join("app");
    let path_dir = root.join("path");
    let _ = std::fs::create_dir_all(&env_dir);
    let _ = std::fs::create_dir_all(&app_dir);
    let _ = std::fs::create_dir_all(&path_dir);

    let exe_name = format!("ffprobe{}", std::env::consts::EXE_SUFFIX);
    let env_exe = env_dir.join(&exe_name);
    let app_exe = app_dir.join(&exe_name);
    let path_exe = path_dir.join(&exe_name);
    std::fs::write(&env_exe, b"").expect("create env tool");
    std::fs::write(&app_exe, b"").expect("create app tool");
    std::fs::write(&path_exe, b"").expect("create path tool");

    let path_var = std::env::join_paths([&path_dir]).expect("join paths");
    assert_eq!(
        resolve_tool_in("ffprobe", Some(&app_dir), Some(&env_dir), Some(&path_var)),
        Some(env_exe)
    );
    assert_eq!(
        resolve_tool_in("ffprobe", Some(&app_dir), None, Some(&path_var)),
        Some(app_exe)
    );
    assert_eq!(
        resolve_tool_in("ffprobe", None, None, Some(&path_var)),
        Some(path_exe)
    );
    assert_eq!(
        resolve_tool_in(
            "nonexistent_prismlab_tool",
            Some(&app_dir),
            Some(&env_dir),
            Some(&path_var)
        ),
        None
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// When `ffprobe` is missing, importing video or compressed audio must fail clearly without
/// creating fake placeholder clips in the media pool.
#[test]
fn missing_ffprobe_reports_error_and_creates_no_placeholder_clip() {
    if resolve_tool("ffprobe").is_some() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("prismlab_noprobes_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let mp4_path = dir.join("sample.mp4");
    let mp3_path = dir.join("sample.mp3");
    std::fs::write(&mp4_path, b"not-a-real-mp4").expect("write sample mp4");
    std::fs::write(&mp3_path, b"not-a-real-mp3").expect("write sample mp3");

    let mut engine = EditorEngine::new_empty().expect("create engine");
    let imported = engine.import_media_paths(&[mp4_path, mp3_path]);
    assert!(
        imported.is_empty(),
        "expected no placeholder imports, got {imported:?}"
    );
    let snap = engine.snapshot();
    assert!(
        snap.project.media_pool.is_empty(),
        "media pool must stay empty"
    );
    assert!(
        snap.last_status.to_ascii_lowercase().contains("ffprobe"),
        "status should mention missing ffprobe, got: {}",
        snap.last_status
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Imports real generated PNG and WAV files from a folder with spaces and non-English characters,
/// verifying both quoted ("Copy as path") single-file import and folder import.
#[test]
fn import_paths_with_spaces_non_english_and_quotes() {
    let dir = std::env::temp_dir().join(format!(
        "PrismLab_import_{}_日本語 folder",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);

    let png_path = dir.join("test frame éàü.png");
    let wav_path = dir.join("test tone 中文.wav");

    let img = RgbaImage::new(64, 36, [210, 40, 30, 255]);
    save_image_file(&png_path, &img, ImageFormat::Png).expect("write generated PNG");
    let tone = generate_tone(440.0, 48_000, 0.25, 0.5);
    let wav_bytes = encode_wav_pcm16(&tone).expect("encode generated WAV");
    std::fs::write(&wav_path, wav_bytes).expect("write generated WAV");

    // 1. Single quoted file path (Windows "Copy as path" format).
    let mut engine = EditorEngine::new_empty().expect("create engine");
    let quoted_png = PathBuf::from(format!("\"{}\"", png_path.display()));
    let imported = engine.import_media_folder(&quoted_png);
    assert_eq!(imported.len(), 1, "expected quoted PNG import to succeed");
    let pool_after_png = engine.snapshot().project.media_pool.clone();
    assert_eq!(pool_after_png.len(), 1);
    assert_eq!(pool_after_png[0].width, 64);
    assert_eq!(pool_after_png[0].height, 36);
    assert_eq!(pool_after_png[0].resolution, "64x36");

    // 2. Quoted folder path containing spaces & non-English characters.
    let mut folder_engine = EditorEngine::new_empty().expect("create folder engine");
    let quoted_dir = PathBuf::from(format!("  \"{}\"  ", dir.display()));
    let imported_dir = folder_engine.import_media_folder(&quoted_dir);
    assert_eq!(
        imported_dir.len(),
        2,
        "expected both PNG and WAV to import from folder, got {imported_dir:?}"
    );
    let pool = folder_engine.snapshot().project.media_pool.clone();
    assert!(
        pool.iter()
            .any(|a| a.codec.contains("PNG") && a.width == 64 && a.height == 36)
    );
    assert!(
        pool.iter()
            .any(|a| a.has_audio && a.sample_rate_hz == 48_000)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// A solid red clip must show up red in the viewer. Skips cleanly when ffmpeg is not installed.
#[test]
fn preview_shows_imported_video_pixels() {
    let path = std::env::temp_dir().join(format!("prismlab_red_{}.mp4", std::process::id()));
    let made = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x180:r=24:d=1",
        ])
        .args(["-pix_fmt", "yuv420p"])
        .arg(&path)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        return;
    }
    let mut engine = EditorEngine::new_empty().expect("engine");
    let quoted = PathBuf::from(format!("\"{}\"", path.display()));
    assert_eq!(engine.import_media_folder(&quoted).len(), 1);
    let asset = engine.snapshot().project.media_pool[0].id;
    assert!(engine.append_media_asset(asset, 1, None).is_some());
    engine.set_playhead(0);
    let image = engine.preview_frame(64, 36);
    let px = &image.data[(18 * 64 + 32) * 4..][..3];
    assert!(px[0] > 180 && px[1] < 70 && px[2] < 70, "got {px:?}");
    let _ = std::fs::remove_file(path);
}

/// Task 1.3: background import removes the silent 64-file cap, reports per-file errors,
/// optionally appends imported clips to the timeline, and renders real pixels/thumbnails.
#[test]
fn background_import_more_than_64_files_with_errors_and_real_thumbnail() {
    let dir = std::env::temp_dir().join(format!("prismlab_bg_import_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);

    let img = RgbaImage::new(32, 18, [220, 35, 25, 255]);
    for i in 0..70 {
        let p = dir.join(format!("clip_{i:03}.png"));
        save_image_file(&p, &img, ImageFormat::Png).expect("write PNG");
    }
    let bad_path = dir.join("missing.mp4");

    // 1. Folder import imports all 70 files (no silent 64-file limit).
    let mut engine = EditorEngine::new_empty().expect("create engine");
    assert!(engine.start_import_folder(&dir, false));
    let mut done = false;
    for _ in 0..200 {
        if engine.poll_import() {
            done = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(done, "background folder import should complete");
    assert_eq!(engine.snapshot().project.media_pool.len(), 70);

    // 2. Mixed valid + invalid paths with append_to_timeline = true.
    let good_png = dir.join("clip_000.png");
    let mut tl_engine = EditorEngine::new_empty().expect("create timeline engine");
    assert!(tl_engine.start_import_paths(vec![good_png, bad_path], true));
    let mut tl_done = false;
    for _ in 0..200 {
        if tl_engine.poll_import() {
            tl_done = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(tl_done, "background path import should complete");
    let snap = tl_engine.snapshot();
    assert_eq!(snap.project.media_pool.len(), 1);
    assert_eq!(snap.project.timeline.tracks[0].clips.len(), 1);
    assert!(
        snap.last_status.contains("1 failed"),
        "expected per-file failure summary, got: {}",
        snap.last_status
    );

    // 3. Real viewer frame AND real timeline filmstrip thumbnail show red pixels.
    let asset_id = snap.project.media_pool[0].id;
    let thumb = tl_engine
        .clip_thumbnail(asset_id, 0, 32, 18)
        .expect("thumbnail for PNG clip");
    let tpx = &thumb.data[(9 * 32 + 16) * 4..][..3];
    assert!(
        tpx[0] > 200 && tpx[1] < 60 && tpx[2] < 60,
        "thumb got {tpx:?}"
    );
    let frame = tl_engine.preview_frame(64, 36);
    let fpx = &frame.data[(18 * 64 + 32) * 4..][..3];
    assert!(
        fpx[0] > 200 && fpx[1] < 60 && fpx[2] < 60,
        "frame got {fpx:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Task 1.5 + native aspect ratio: still images keep their native dimensions in preview,
/// can be trimmed shorter or extended beyond 120 frames, and display real pixels on every frame.
#[test]
fn still_image_trim_and_native_preview_dimensions() {
    let dir = std::env::temp_dir().join(format!("prismlab_still_t15_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let png_path = dir.join("portrait.png");
    let img = RgbaImage::new(108, 192, [40, 180, 220, 255]);
    save_image_file(&png_path, &img, ImageFormat::Png).expect("write portrait PNG");

    let mut engine = EditorEngine::new_empty().expect("create engine");
    assert_eq!(engine.import_media_paths(&[png_path]).len(), 1);
    let asset = engine.snapshot().project.media_pool[0].clone();
    assert_eq!(asset.duration_frames, 120);

    let clip_id = engine
        .append_media_asset(asset.id, 1, None)
        .expect("append still image");

    // Native portrait dimensions must be preserved (not stretched to 640x360).
    assert_eq!(engine.preview_dimensions(1920, 1080), (108, 192));

    // Still image can be extended past 120 frames and shortened freely.
    assert!(engine.trim_clip(clip_id, "right", 100));
    assert_eq!(
        engine.snapshot().project.timeline.tracks[0].clips[0].duration_frames,
        220
    );
    assert!(engine.trim_clip(clip_id, "right", -50));
    assert_eq!(
        engine.snapshot().project.timeline.tracks[0].clips[0].duration_frames,
        170
    );

    // Every frame across the extended duration renders real still-image pixels.
    for f in [0_i64, 100, 169] {
        engine.set_playhead(f);
        let (pw, ph) = engine.preview_dimensions(1920, 1080);
        let out = engine.preview_frame(pw, ph);
        assert_eq!((out.width, out.height), (108, 192));
        let px = out.pixel(54, 96);
        assert!(
            px[0] < 70 && px[1] > 150 && px[2] > 190,
            "unexpected pixel at frame {f}: {px:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Task 1.6: offline media detection, relink recovery, and failed project load safety.
#[test]
fn offline_media_detection_relink_and_failed_load_preserves_project() {
    let root = std::env::temp_dir().join(format!("prismlab_relink_t16_{}", std::process::id()));
    let dir_a = root.join("src_a");
    let dir_b = root.join("src_b");
    let _ = std::fs::create_dir_all(&dir_a);
    let _ = std::fs::create_dir_all(&dir_b);

    let orig_png = dir_a.join("moved_clip.png");
    let moved_png = dir_b.join("moved_clip.png");
    let img = RgbaImage::new(64, 36, [30, 210, 90, 255]);
    save_image_file(&orig_png, &img, ImageFormat::Png).expect("write PNG");

    let mut engine = EditorEngine::new_empty_named("SafeProject").expect("create engine");
    assert_eq!(
        engine
            .import_media_paths(std::slice::from_ref(&orig_png))
            .len(),
        1
    );
    let asset_id = engine.snapshot().project.media_pool[0].id;
    assert!(engine.append_media_asset(asset_id, 1, None).is_some());
    assert!(engine.offline_media_assets().is_empty());

    // Move the backing file to simulate offline media.
    std::fs::rename(&orig_png, &moved_png).expect("move PNG");
    assert_eq!(engine.offline_media_assets(), vec![asset_id]);

    // Relink by searching dir_b and verify pixels decode again.
    assert_eq!(engine.relink_offline_media(&[dir_b]), 1);
    assert!(engine.offline_media_assets().is_empty());
    let out = engine.preview_frame(64, 36);
    let px = out.pixel(32, 18);
    assert!(
        px[0] < 60 && px[1] > 180 && px[2] < 120,
        "relinked pixel: {px:?}"
    );

    // Failed project load must NOT modify the in-memory project or corrupt file on disk.
    let bad_project = root.join("broken.plp.json");
    let bad_bytes = b"{ not valid json";
    std::fs::write(&bad_project, bad_bytes).expect("write corrupt project");
    assert!(engine.load_project_from_file(&bad_project).is_err());
    assert_eq!(engine.snapshot().project.name, "SafeProject");
    assert_eq!(engine.snapshot().project.media_pool.len(), 1);
    assert_eq!(
        std::fs::read(&bad_project).expect("read corrupt project"),
        bad_bytes
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Task 0.2: recursive streaming background import with per-file errors + non-blocking thumbnail worker.
#[test]
fn task_0_2_streaming_import_and_background_thumbnails() {
    let root = std::env::temp_dir().join(format!("prismlab_t02_{}", std::process::id()));
    let nested = root.join("nested_sub");
    let _ = std::fs::create_dir_all(&nested);

    let good_png = nested.join("good_frame.png");
    let bad_png = nested.join("corrupt.png");
    let img = RgbaImage::new(64, 36, [220, 90, 40, 255]);
    save_image_file(&good_png, &img, ImageFormat::Png).expect("write good PNG");
    std::fs::write(&bad_png, b"not a valid png").expect("write corrupt PNG");

    let mut engine = EditorEngine::new_empty().expect("create engine");
    assert!(engine.start_import_folder(&root, false));
    assert!(engine.is_importing());

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while engine.is_importing() && std::time::Instant::now() < deadline {
        let _ = engine.poll_import();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!engine.is_importing(), "import worker should complete");

    let snap = engine.snapshot();
    assert_eq!(
        snap.project.media_pool.len(),
        1,
        "only valid file should import"
    );
    assert_eq!(snap.project.media_pool[0].name, "good_frame.png");
    assert!(
        snap.last_status.contains("1 failed"),
        "expected per-file error summary, got: {}",
        snap.last_status
    );

    let asset_id = snap.project.media_pool[0].id;
    // First call must return None immediately (non-blocking) and enqueue work.
    assert!(engine.request_thumbnail(asset_id, 0, 64, 36).is_none());
    assert!(engine.has_pending_thumbnails());

    let thumb_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while engine.has_pending_thumbnails() && std::time::Instant::now() < thumb_deadline {
        let _ = engine.poll_thumbnails();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        !engine.has_pending_thumbnails(),
        "thumbnail worker should complete"
    );

    let thumb = engine
        .request_thumbnail(asset_id, 0, 64, 36)
        .expect("cached thumbnail should be ready");
    assert_eq!((thumb.width, thumb.height), (64, 36));
    let px = thumb.pixel(32, 18);
    assert!(
        px[0] > 180 && px[1] < 130 && px[2] < 80,
        "unexpected pixel: {px:?}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// Task 0.4: lazy shared immutable snapshots & playhead moves do not mark the project dirty.
#[test]
fn task_0_4_lazy_project_snapshots_and_clean_playhead_moves() {
    let mut engine = EditorEngine::new_demo().expect("create demo engine");
    assert!(!engine.is_dirty());

    let s1 = engine.snapshot();
    let s2 = engine.snapshot();
    assert!(
        std::sync::Arc::ptr_eq(&s1.project, &s2.project),
        "idle snapshots must reuse the same Arc<Project>"
    );

    // Moving the playhead must NOT mark the project dirty (prevents spurious autosaves).
    engine.set_playhead(12);
    assert!(!engine.is_dirty(), "playhead move must not dirty project");
    let s3 = engine.snapshot();
    assert_eq!(s3.project.timeline.playhead_frame, 12);

    // Multiple edits between snapshots produce a single updated Arc on the next snapshot().
    let _ = engine.add_track("Video 2", nle_core::TrackKind::Video);
    let _ = engine.add_track("Video 3", nle_core::TrackKind::Video);
    assert!(engine.is_dirty());
    let s4 = engine.snapshot();
    let s5 = engine.snapshot();
    assert!(!std::sync::Arc::ptr_eq(&s3.project, &s4.project));
    assert!(std::sync::Arc::ptr_eq(&s4.project, &s5.project));
    assert_eq!(
        s4.project.timeline.tracks.len(),
        s3.project.timeline.tracks.len() + 2
    );
}

/// Task 0.5: atomic save (synced temp + rename), safe failed load, and autosave recovery.
#[test]
fn task_0_5_atomic_save_safe_failed_load_and_autosave_recovery() {
    let root = std::env::temp_dir().join(format!("prismlab_t05_{}", std::process::id()));
    let autosave_dir = root.join("autosave");
    let proj_path = root.join("project_a.plp.json");
    let corrupt_path = root.join("corrupt.plp.json");
    let _ = std::fs::create_dir_all(&root);

    let mut engine = EditorEngine::new_empty_named("ProjectA").expect("create engine");
    assert!(engine.current_project_path().is_none());

    // Add a real generated PNG so the project has media.
    let png = root.join("frame.png");
    save_image_file(
        &png,
        &RgbaImage::new(32, 18, [40, 140, 220, 255]),
        ImageFormat::Png,
    )
    .expect("write PNG");
    assert_eq!(
        engine.import_media_paths(std::slice::from_ref(&png)).len(),
        1
    );
    assert!(engine.is_dirty());

    // Atomic save clears dirty, tracks current_project_path, and leaves no .tmp file.
    engine.save_project_atomic(&proj_path).expect("atomic save");
    assert!(!engine.is_dirty());
    assert_eq!(engine.current_project_path(), Some(proj_path.as_path()));
    assert!(!proj_path.with_extension("tmp").exists());

    // Failed load must preserve in-memory project, current_project_path, and corrupt file bytes.
    let bad_bytes = b"{ truncated json";
    std::fs::write(&corrupt_path, bad_bytes).expect("write corrupt");
    assert!(engine.load_project_from_file(&corrupt_path).is_err());
    assert_eq!(engine.snapshot().project.name, "ProjectA");
    assert_eq!(engine.current_project_path(), Some(proj_path.as_path()));
    assert_eq!(
        std::fs::read(&corrupt_path).expect("read corrupt"),
        bad_bytes
    );

    // Autosave + crash recovery roundtrip.
    let _ = engine.add_track("Video 2", nle_core::TrackKind::Video);
    assert!(engine.is_dirty());
    let saved = engine
        .autosave_to(&autosave_dir)
        .expect("autosave")
        .expect("dirty project must write autosave");
    assert!(saved.is_file());

    let mut recovered = EditorEngine::new_empty().expect("create fresh engine");
    let rec_path = recovered
        .recover_latest_autosave(&autosave_dir)
        .expect("recover")
        .expect("autosave must be recovered");
    assert_eq!(rec_path, saved);
    assert_eq!(recovered.snapshot().project.name, "ProjectA");
    assert_eq!(recovered.snapshot().project.media_pool.len(), 1);
    assert_eq!(recovered.snapshot().project.timeline.tracks.len(), 6);

    let _ = std::fs::remove_dir_all(&root);
}
