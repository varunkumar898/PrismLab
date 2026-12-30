use nle_core::{
    Action, BitDepth, CodecFamily, ColorGrade, ColorPrimaries, ColorRange, ContainerFormat,
    CoreError, EditorEngine, FrameCache, FrameKey, KeyEvent, KeyframeEntry, KeyframeIndex,
    MatrixCoefficients, MediaDecoder, MediaStreamInfo, Page, PixelFormat, RationalFps,
    RenderPolicy, StreamProfile, SyntheticFrameDecoder, Timecode, Tool, TransferCharacteristics,
    ViewerFocus, compute_pcm_peaks, detect_container, relink_media_path, resolve_shortcut,
    select_render_policy, validate_project,
};

fn key(k: &str, ctrl: bool, shift: bool, alt: bool) -> KeyEvent {
    KeyEvent {
        key: k.to_owned(),
        ctrl,
        shift,
        alt,
    }
}

#[test]
fn resolve_style_page_and_transport_shortcuts() {
    assert_eq!(
        resolve_shortcut(&key("2", false, true, false)),
        Some(Action::SwitchPage { page: Page::Media })
    );
    assert_eq!(
        resolve_shortcut(&key("4", false, true, false)),
        Some(Action::SwitchPage { page: Page::Edit })
    );
    assert_eq!(
        resolve_shortcut(&key("^", false, true, false)),
        Some(Action::SwitchPage { page: Page::Color })
    );
    assert_eq!(
        resolve_shortcut(&key("8", false, true, false)),
        Some(Action::SwitchPage {
            page: Page::Deliver
        })
    );
    assert_eq!(
        resolve_shortcut(&key(" ", false, false, false)),
        Some(Action::TogglePlayPause)
    );
    assert_eq!(
        resolve_shortcut(&key("b", true, false, false)),
        Some(Action::SplitAtPlayhead)
    );
    assert_eq!(
        resolve_shortcut(&key("b", false, false, false)),
        Some(Action::SelectTool { tool: Tool::Blade })
    );
    assert_eq!(
        resolve_shortcut(&key("z", true, false, false)),
        Some(Action::Undo)
    );
    assert_eq!(
        resolve_shortcut(&key("z", true, true, false)),
        Some(Action::Redo)
    );
    assert_eq!(
        resolve_shortcut(&key("z", false, true, false)),
        Some(Action::ZoomToFit)
    );
}

#[test]
fn split_undo_redo_and_shuttle_behave_deterministically() -> Result<(), CoreError> {
    let mut engine = EditorEngine::new_demo()?;
    let initial_clips: usize = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .map(|t| t.clips.len())
        .sum();

    let selected_id = engine.snapshot().selected_clip_id;
    // Playhead starts at frame 72 inside V1 A001 (0..168, selected by default) and A1 (0..312).
    // With a clip selected, SplitAtPlayhead cuts ONLY the selected clip (and its linked partner).
    engine.apply_action(Action::SplitAtPlayhead);
    let after_selected_split: usize = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .map(|t| t.clips.len())
        .sum();
    assert_eq!(after_selected_split, initial_clips + 1);

    engine.apply_action(Action::Undo);
    // With no clip selected, SplitAtPlayhead splits all unlocked tracks under the playhead.
    engine.select_clip(None);
    engine.apply_action(Action::SplitAtPlayhead);
    let after_split: usize = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .map(|t| t.clips.len())
        .sum();
    assert_eq!(after_split, initial_clips + 2);

    engine.apply_action(Action::Undo);
    let after_undo: usize = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .map(|t| t.clips.len())
        .sum();
    assert_eq!(after_undo, initial_clips);

    engine.apply_action(Action::Redo);
    let after_redo: usize = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .map(|t| t.clips.len())
        .sum();
    assert_eq!(after_redo, initial_clips + 2);

    // Shuttle speed escalation: 1x -> 2x -> stop.
    engine.apply_action(Action::ShuttleForward);
    engine.apply_action(Action::ShuttleForward);
    assert_eq!(engine.snapshot().shuttle_speed, 2);
    engine.tick(3);
    assert_eq!(engine.snapshot().project.timeline.playhead_frame, 78);
    engine.apply_action(Action::ShuttleStop);
    assert!(!engine.snapshot().playing);

    // Viewer toggle and color grade undoable mutation.
    engine.apply_action(Action::ToggleViewerFocus);
    assert_eq!(engine.snapshot().viewer_focus, ViewerFocus::Source);
    engine.select_clip(selected_id);
    engine.update_selected_grade(ColorGrade {
        gain: 1.5,
        ..ColorGrade::default()
    });
    assert!(engine.snapshot().undo_depth >= 2);
    Ok(())
}

#[test]
fn timecode_formatting_is_frame_accurate() {
    let tc = Timecode { fps: 24 };
    assert_eq!(tc.format_frames(0), "00:00:00:00");
    assert_eq!(tc.format_frames(72), "00:00:03:00");
    assert_eq!(tc.format_frames(1463), "00:01:00:23");
}

#[test]
fn trim_move_track_controls_and_media_append() -> Result<(), CoreError> {
    let mut engine = EditorEngine::new_demo()?;

    // Left trim shifts start_frame forward, shrinks duration, and advances source_in_frame.
    assert!(engine.trim_clip(101, "left", 24));
    let clip = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .find(|c| c.id == 101)
        .cloned();
    assert_eq!(clip.as_ref().map(|c| c.start_frame), Some(24));
    assert_eq!(clip.as_ref().map(|c| c.duration_frames), Some(144));
    assert_eq!(clip.as_ref().map(|c| c.source_in_frame), Some(24));

    // Right trim extends duration.
    assert!(engine.trim_clip(101, "right", 10));
    let after_right = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .find(|c| c.id == 101)
        .map(|c| c.duration_frames);
    assert_eq!(after_right, Some(154));

    // Locking track 1 blocks trims and moves.
    assert!(engine.toggle_track_lock(1));
    assert!(!engine.trim_clip(101, "right", 5));
    assert!(!engine.move_clip(101, 48, Some(2)));
    assert!(engine.toggle_track_lock(1));
    assert!(engine.toggle_track_mute(3));

    // Moving clip 101 onto track 2 succeeds once unlocked.
    assert!(engine.move_clip(101, 48, Some(2)));
    let moved_track = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .find(|t| t.clips.iter().any(|c| c.id == 101))
        .map(|t| t.id);
    assert_eq!(moved_track, Some(2));

    // Verify revision-based Arc<Project> sharing avoids deep clone per frame.
    let s1 = engine.snapshot();
    let s2 = engine.snapshot();
    assert_eq!(s1.revision, s2.revision);
    assert!(std::sync::Arc::ptr_eq(&s1.project, &s2.project));

    // Append media asset onto track 1 and verify JSON round-trip.
    let new_id = engine.append_media_asset(3, 1, None);
    assert!(new_id.is_some());
    let json = engine
        .export_project_json()
        .map_err(|e| CoreError::PoolBuild(e.to_string()))?;
    engine.import_project_json(&json)?;
    assert_eq!(engine.snapshot().project.name, "CleanRoom_Studio_Demo");
    Ok(())
}

#[test]
fn phase1_validation_source_clamp_reject_track_undo_and_autosave() -> Result<(), CoreError> {
    let mut engine = EditorEngine::new_demo()?;

    // 1. Source media length clamping on right trim (clip 101 -> asset 1, duration 180).
    assert!(engine.trim_clip(101, "right", 500));
    let dur = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .find(|c| c.id == 101)
        .map(|c| c.duration_frames);
    assert_eq!(dur, Some(180));

    // 2. Reject invalid destination track ID (no silent fallback to source track).
    assert!(!engine.move_clip(101, 48, Some(999)));

    // 3. Mute, lock, and In/Out marks are all undoable.
    let u0 = engine.snapshot().undo_depth;
    assert!(engine.toggle_track_mute(3));
    assert!(engine.snapshot().undo_depth == u0 + 1);
    engine.apply_action(Action::Undo);
    let a1_muted = engine
        .snapshot()
        .project
        .timeline
        .tracks
        .iter()
        .find(|t| t.id == 3)
        .map(|t| t.muted);
    assert_eq!(a1_muted, Some(false));

    engine.apply_action(Action::MarkIn);
    assert!(engine.snapshot().project.timeline.mark_in.is_some());
    engine.apply_action(Action::Undo);
    assert!(engine.snapshot().project.timeline.mark_in.is_none());

    // 4. Validation catches bad FPS, negative duration, overflow, missing asset, mark order.
    let base = (*engine.snapshot().project).clone();
    let mut bad_fps = base.clone();
    bad_fps.timeline.fps = 0;
    assert!(validate_project(&bad_fps).is_err());

    let mut bad_marks = base.clone();
    bad_marks.timeline.mark_in = Some(50);
    bad_marks.timeline.mark_out = Some(10);
    assert!(validate_project(&bad_marks).is_err());

    let mut overflow = base.clone();
    overflow.timeline.tracks[0].clips[0].start_frame = i64::MAX - 5;
    overflow.timeline.tracks[0].clips[0].duration_frames = 20;
    assert!(validate_project(&overflow).is_err());

    let mut bad_asset = base;
    bad_asset.timeline.tracks[0].clips[0].asset_id = Some(42_424);
    assert!(validate_project(&bad_asset).is_err());

    // 5. Atomic save, load, autosave, and crash recovery.
    let tmp_dir = std::env::temp_dir().join("prismlab_phase1_test");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    let proj_path = tmp_dir.join("test.plp.json");
    engine.save_project_atomic(&proj_path)?;
    assert!(!engine.is_dirty());

    engine.apply_action(Action::AddMarker);
    assert!(engine.is_dirty());
    let recovered = engine.autosave_to(&tmp_dir.join("autosave"))?;
    assert!(recovered.is_some());

    let mut fresh = EditorEngine::new_empty()?;
    assert!(
        fresh
            .recover_latest_autosave(&tmp_dir.join("autosave"))?
            .is_some()
    );
    assert_eq!(fresh.snapshot().project.name, "CleanRoom_Studio_Demo");
    let _ = std::fs::remove_dir_all(&tmp_dir);

    // 6. PrismLab renamed page labels.
    assert_eq!(Page::Fusion.label(), "Compose");
    assert_eq!(Page::Fairlight.label(), "Audio");
    assert_eq!(Page::Deliver.label(), "Export");
    Ok(())
}

#[test]
fn synthetic_ffi_decoder_produces_expected_descriptors() {
    let mut decoder = SyntheticFrameDecoder::new(
        MediaStreamInfo {
            width: 3840,
            height: 2160,
            fps: RationalFps {
                num: 24_000,
                den: 1_001,
            },
            duration_frames: 100,
            sample_rate_hz: 48_000,
            channels: 2,
            primaries: ColorPrimaries::Bt709,
            transfer: TransferCharacteristics::Bt709,
            matrix: MatrixCoefficients::Bt709,
            range: ColorRange::Limited,
        },
        PixelFormat::Rgba8,
    );
    let v = decoder.decode_video_desc(10);
    assert_eq!(v.map(|d| d.planes[0].stride_bytes), Some(3840 * 4));
    assert_eq!(v.map(|d| d.plane_count), Some(1));
    assert_eq!(v.map(|d| d.pts_frame), Some(10));
    assert!(decoder.decode_video_desc(100).is_none());

    // Verify NV12 vs P010 multi-plane stride fix.
    let nv12 = nle_core::VideoFrameDesc::build(
        1920,
        1080,
        PixelFormat::Nv12,
        0,
        nle_core::ColorInfo::default(),
    );
    assert_eq!(nv12.plane_count, 2);
    assert_eq!(nv12.planes[0].stride_bytes, 1920);
    assert_eq!(nv12.planes[1].stride_bytes, 1920);
    assert_eq!(nv12.planes[1].height, 540);
    assert_eq!(nv12.planes[1].offset_bytes, 1920 * 1080);

    let p010 = nle_core::VideoFrameDesc::build(
        1920,
        1080,
        PixelFormat::P010,
        0,
        nle_core::ColorInfo {
            primaries: ColorPrimaries::Bt2020,
            transfer: TransferCharacteristics::Pq,
            matrix: MatrixCoefficients::Bt2020Ncl,
            range: ColorRange::Limited,
        },
    );
    assert_eq!(p010.plane_count, 2);
    assert_eq!(p010.planes[0].stride_bytes, 3840);
    assert_eq!(p010.planes[1].stride_bytes, 3840);
    assert_eq!(p010.planes[1].height, 540);
    assert_eq!(p010.planes[1].offset_bytes, 3840 * 1080);

    // Rational 24000/1001 fps cadence: 48000 / 23.976 = 2002 samples per frame (not 48000/23).
    let a = decoder.decode_audio_desc(10);
    assert_eq!(a.map(|d| d.frame_count), Some((48_000 * 1001) / 24_000));
    assert_eq!(a.map(|d| d.channels), Some(2));
}

#[test]
fn phase2_keyframe_autosort_pcm_peaks_and_relinking() -> Result<(), CoreError> {
    // Out-of-order inserts must stay sorted automatically.
    let mut idx = KeyframeIndex::default();
    idx.push(KeyframeEntry {
        pts_frame: 96,
        byte_offset: 300,
        size_bytes: 50,
    });
    idx.push(KeyframeEntry {
        pts_frame: 0,
        byte_offset: 0,
        size_bytes: 50,
    });
    idx.push(KeyframeEntry {
        pts_frame: 48,
        byte_offset: 150,
        size_bytes: 50,
    });
    assert_eq!(idx.lookup_floor(50).map(|e| e.pts_frame), Some(48));
    assert_eq!(idx.lookup_floor(0).map(|e| e.pts_frame), Some(0));

    // Real PCM peak extraction.
    let peaks = compute_pcm_peaks(&[0, 16_383, -32_767, 0], 2);
    assert_eq!(peaks.len(), 2);
    assert!(peaks[0] > 0.49 && peaks[0] < 0.51);
    assert!(peaks[1] > 0.99);

    // Relinking finds moved file by filename in search dirs.
    let dir = std::env::temp_dir().join("prismlab_relink_test");
    std::fs::create_dir_all(&dir)?;
    let moved = dir.join("clip_a.mov");
    std::fs::write(&moved, b"stub")?;
    let found = relink_media_path(
        std::path::Path::new("/nonexistent/clip_a.mov"),
        std::slice::from_ref(&dir),
    );
    assert_eq!(found, Some(moved));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn streaming_cache_keyframe_index_and_lossless_policy() {
    // 1. Bounded LRU frame cache evicts oldest entry strictly within byte budget.
    let mut cache = FrameCache::new(1024);
    cache.insert(
        FrameKey {
            asset_id: 1,
            pts_frame: 0,
        },
        vec![1; 512],
    );
    cache.insert(
        FrameKey {
            asset_id: 1,
            pts_frame: 1,
        },
        vec![2; 512],
    );
    assert!(
        cache
            .get(&FrameKey {
                asset_id: 1,
                pts_frame: 0
            })
            .is_some()
    );
    // Inserting frame 2 must evict frame 1 (least recently used), keeping frame 0.
    cache.insert(
        FrameKey {
            asset_id: 1,
            pts_frame: 2,
        },
        vec![3; 512],
    );
    assert!(
        cache
            .get(&FrameKey {
                asset_id: 1,
                pts_frame: 0
            })
            .is_some()
    );
    assert!(
        cache
            .get(&FrameKey {
                asset_id: 1,
                pts_frame: 1
            })
            .is_none()
    );
    assert_eq!(cache.stats().evictions, 1);

    // 2. Keyframe GOP index performs O(log n) floor lookup.
    let mut idx = KeyframeIndex::default();
    idx.push(KeyframeEntry {
        pts_frame: 0,
        byte_offset: 0,
        size_bytes: 1000,
    });
    idx.push(KeyframeEntry {
        pts_frame: 48,
        byte_offset: 50_000,
        size_bytes: 1200,
    });
    idx.push(KeyframeEntry {
        pts_frame: 96,
        byte_offset: 120_000,
        size_bytes: 1100,
    });
    idx.sort();
    assert_eq!(idx.lookup_floor(70).map(|e| e.pts_frame), Some(48));
    assert_eq!(idx.lookup_floor(96).map(|e| e.pts_frame), Some(96));

    // 3. Container signature detection.
    assert_eq!(
        detect_container(b"\x00\x00\x00\x18ftypqt  "),
        ContainerFormat::Mov
    );
    assert_eq!(
        detect_container(b"\x00\x00\x00\x18ftypisom"),
        ContainerFormat::Mp4
    );
    assert_eq!(
        detect_container(&[0x1A, 0x45, 0xDF, 0xA3]),
        ContainerFormat::Mkv
    );
    assert_eq!(
        detect_container(b"RIFF\x00\x00\x00\x00WAVE"),
        ContainerFormat::Wav
    );

    // 4. Lossless-first render policy decision across 10-bit/12-bit media.
    let src_10bit = StreamProfile {
        container: ContainerFormat::Mov,
        codec: CodecFamily::ProRes,
        bit_depth: BitDepth::Bit10,
        width: 3840,
        height: 2160,
        fps: 24,
    };
    let dst_12bit = StreamProfile {
        bit_depth: BitDepth::Bit12,
        ..src_10bit.clone()
    };
    assert_eq!(
        select_render_policy(&src_10bit, &src_10bit, false),
        RenderPolicy::SmartStreamCopy
    );
    assert_eq!(
        select_render_policy(&src_10bit, &dst_12bit, true),
        RenderPolicy::LosslessTranscode
    );
}
