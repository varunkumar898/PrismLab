use nle_core::{
    Action, BitDepth, CodecFamily, ColorGrade, ContainerFormat, CoreError, EditorEngine,
    FrameCache, FrameKey, KeyEvent, KeyframeEntry, KeyframeIndex, MediaDecoder, MediaStreamInfo,
    Page, PixelFormat, RenderPolicy, StreamProfile, SyntheticFrameDecoder, Timecode, Tool,
    ViewerFocus, detect_container, resolve_shortcut, select_render_policy,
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
        Some(Action::SwitchPage { page: Page::Deliver })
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

    // Playhead starts at frame 72 inside V1 A001 (0..168) and A1 (0..312).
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

    // Append media asset onto track 1 and verify JSON round-trip.
    let new_id = engine.append_media_asset(3, 1, None);
    assert!(new_id.is_some());
    let json = engine
        .export_project_json()
        .map_err(|e| CoreError::PoolBuild(e.to_string()))?;
    engine
        .import_project_json(&json)
        .map_err(|e| CoreError::PoolBuild(e.to_string()))?;
    assert_eq!(engine.snapshot().project.name, "CleanRoom_Studio_Demo");
    Ok(())
}

#[test]
fn synthetic_ffi_decoder_produces_expected_descriptors() {
    let mut decoder = SyntheticFrameDecoder::new(
        MediaStreamInfo {
            width: 3840,
            height: 2160,
            fps: 24,
            duration_frames: 100,
            sample_rate_hz: 48_000,
            channels: 2,
        },
        PixelFormat::Rgba8,
    );
    let v = decoder.decode_video_desc(10);
    assert_eq!(v.map(|d| d.stride_bytes), Some(3840 * 4));
    assert_eq!(v.map(|d| d.pts_frame), Some(10));
    assert!(decoder.decode_video_desc(100).is_none());

    let a = decoder.decode_audio_desc(10);
    assert_eq!(a.map(|d| d.frame_count), Some(2000));
    assert_eq!(a.map(|d| d.channels), Some(2));
}

#[test]
fn streaming_cache_keyframe_index_and_lossless_policy() {
    // 1. Bounded LRU frame cache evicts oldest entry strictly within byte budget.
    let mut cache = FrameCache::new(1024);
    cache.insert(FrameKey { asset_id: 1, pts_frame: 0 }, vec![1; 512]);
    cache.insert(FrameKey { asset_id: 1, pts_frame: 1 }, vec![2; 512]);
    assert!(cache.get(&FrameKey { asset_id: 1, pts_frame: 0 }).is_some());
    // Inserting frame 2 must evict frame 1 (least recently used), keeping frame 0.
    cache.insert(FrameKey { asset_id: 1, pts_frame: 2 }, vec![3; 512]);
    assert!(cache.get(&FrameKey { asset_id: 1, pts_frame: 0 }).is_some());
    assert!(cache.get(&FrameKey { asset_id: 1, pts_frame: 1 }).is_none());
    assert_eq!(cache.stats().evictions, 1);

    // 2. Keyframe GOP index performs O(log n) floor lookup.
    let mut idx = KeyframeIndex::default();
    idx.push(KeyframeEntry { pts_frame: 0, byte_offset: 0, size_bytes: 1000 });
    idx.push(KeyframeEntry { pts_frame: 48, byte_offset: 50_000, size_bytes: 1200 });
    idx.push(KeyframeEntry { pts_frame: 96, byte_offset: 120_000, size_bytes: 1100 });
    idx.sort();
    assert_eq!(idx.lookup_floor(70).map(|e| e.pts_frame), Some(48));
    assert_eq!(idx.lookup_floor(96).map(|e| e.pts_frame), Some(96));

    // 3. Container signature detection.
    assert_eq!(detect_container(b"\x00\x00\x00\x18ftypqt  "), ContainerFormat::Mov);
    assert_eq!(detect_container(b"\x00\x00\x00\x18ftypisom"), ContainerFormat::Mp4);
    assert_eq!(detect_container(&[0x1A, 0x45, 0xDF, 0xA3]), ContainerFormat::Mkv);
    assert_eq!(detect_container(b"RIFF\x00\x00\x00\x00WAVE"), ContainerFormat::Wav);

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
    assert_eq!(select_render_policy(&src_10bit, &src_10bit, false), RenderPolicy::SmartStreamCopy);
    assert_eq!(select_render_policy(&src_10bit, &dst_12bit, true), RenderPolicy::LosslessTranscode);
}
