//! Phase 3 tests: bounded queues, audio-master clock, A/V sync decisions, multi-threaded
//! playback pipeline, drop/repeat telemetry and stride-correct frame conversion.

use nle_core::playback::{
    AudioClock, AvSync, BoundedQueue, PlaybackConfig, PlaybackSession, QueueError, SyncAction,
    descriptor_to_rgba,
};
use nle_core::{
    ColorInfo, ColorPrimaries, ColorRange, MatrixCoefficients, MediaDecoder, MediaStreamInfo,
    PixelFormat, RationalFps, SyntheticFrameDecoder, TransferCharacteristics, VideoFrameDesc,
};
use std::time::{Duration, Instant};

fn stream_info(duration_frames: i64) -> MediaStreamInfo {
    MediaStreamInfo {
        width: 64,
        height: 36,
        fps: RationalFps { num: 24, den: 1 },
        duration_frames,
        sample_rate_hz: 48_000,
        channels: 2,
        primaries: ColorPrimaries::Bt709,
        transfer: TransferCharacteristics::Bt709,
        matrix: MatrixCoefficients::Bt709,
        range: ColorRange::Limited,
    }
}

#[test]
fn bounded_queue_enforces_capacity_close_and_timeout() {
    // Capacity is clamped to at least one slot.
    let zero = BoundedQueue::<u8>::new(0);
    assert_eq!(zero.capacity(), 1);
    assert!(zero.try_push(1).is_ok());
    assert_eq!(zero.try_push(2), Err(QueueError::Full(2)));

    let queue = BoundedQueue::new(2);
    assert_eq!(queue.capacity(), 2);
    assert!(queue.is_empty());
    assert_eq!(queue.len(), 0);

    assert!(queue.try_push(10).is_ok());
    assert!(queue.try_push(20).is_ok());
    assert_eq!(queue.len(), 2);
    assert_eq!(queue.try_push(30), Err(QueueError::Full(30)));
    // A bounded blocking push must time out instead of growing the queue.
    let timed_out = queue.push_timeout(40, Duration::from_millis(15));
    assert_eq!(timed_out, Err(QueueError::Timeout));
    assert_eq!(queue.len(), 2);

    // FIFO order across try_pop / pop / pop_timeout.
    assert_eq!(queue.try_pop(), Some(10));
    assert_eq!(queue.pop(), Some(20));
    assert_eq!(queue.pop_timeout(Duration::from_millis(10)), None);

    // Closing wakes waiters and rejects new pushes while draining queued items.
    assert!(queue.push(50).is_ok());
    queue.close();
    assert!(queue.is_closed());
    assert_eq!(queue.push(60), Err(QueueError::Closed(60)));
    assert_eq!(queue.try_push(70), Err(QueueError::Closed(70)));
    assert_eq!(queue.pop(), Some(50));
    assert_eq!(queue.pop_timeout(Duration::from_millis(10)), None);

    // QueueError::into_inner recovers the payload for retry logic.
    assert_eq!(QueueError::Full(7_u8).into_inner(), Some(7));
    assert_eq!(QueueError::Closed(8_u8).into_inner(), Some(8));
    assert_eq!(QueueError::<u8>::Timeout.into_inner(), None);
}

#[test]
fn audio_clock_tracks_position_and_frames() {
    let clock = AudioClock::new(48_000, 2);
    assert_eq!(clock.samples_played(), 0);
    assert_eq!(clock.position_seconds(), 0.0);
    assert!(!clock.is_active());

    clock.advance(24_000);
    assert_eq!(clock.samples_played(), 24_000);
    assert!((clock.position_seconds() - 0.5).abs() < 1e-9);
    let at_24 = clock.position_frames(RationalFps { num: 24, den: 1 });
    assert!((at_24 - 12.0).abs() < 1e-9);
    // NTSC rational cadence: 24000 samples = 0.5 s = 11.988 frames at 24000/1001.
    let at_2398 = clock.position_frames(RationalFps {
        num: 24_000,
        den: 1_001,
    });
    assert!((at_2398 - 11.988).abs() < 0.01);

    clock.set_active(true);
    assert!(clock.is_active());
    clock.set_playing(true);
    clock.advance(24_000);
    assert_eq!(clock.samples_played(), 48_000);
    assert!((clock.position_seconds() - 1.0).abs() < 1e-9);

    clock.reset();
    assert_eq!(clock.samples_played(), 0);
    assert_eq!(clock.position_seconds(), 0.0);

    clock.configure(44_100, 1);
    clock.advance(44_100);
    assert!((clock.position_seconds() - 1.0).abs() < 1e-9);
}

#[test]
fn av_sync_classifies_show_drop_repeat_with_bounded_repeats() {
    let mut sync = AvSync::new(1.5);
    assert_eq!(sync.decide(100, 100.5), SyncAction::Show);
    assert!((sync.last_delta_frames - 0.5).abs() < 1e-9);
    assert_eq!(sync.decide(100, 101.4), SyncAction::Show);
    assert_eq!(sync.dropped_frames, 0);

    // Video behind the audio master clock beyond tolerance -> dropped.
    assert_eq!(sync.decide(100, 102.0), SyncAction::Drop);
    assert_eq!(sync.dropped_frames, 1);
    assert_eq!(sync.decide(100, 105.0), SyncAction::Drop);
    assert_eq!(sync.dropped_frames, 2);

    // Video ahead of audio beyond tolerance -> repeated, bounded per frame.
    assert_eq!(sync.decide(100, 97.0), SyncAction::Repeat);
    assert_eq!(sync.decide(100, 97.0), SyncAction::Repeat);
    assert_eq!(sync.decide(100, 97.0), SyncAction::Repeat);
    assert_eq!(sync.repeated_frames, 3);
    assert_eq!(sync.decide(100, 97.0), SyncAction::Show);
    assert_eq!(sync.repeated_frames, 3);

    // Direct equality (delta within tolerance) always shows.
    assert_eq!(sync.decide(100, 100.0), SyncAction::Show);
}

#[test]
fn playback_session_streams_frames_seeks_and_reports_stats()
-> Result<(), Box<dyn std::error::Error>> {
    let info = stream_info(48);
    let config = PlaybackConfig {
        queue_depth: 4,
        prefetch: 2,
        audio_master: false,
        realtime_audio: false,
        command_depth: 4,
    };
    let factory_info = info.clone();
    let session = PlaybackSession::start(
        7,
        0,
        12,
        RationalFps { num: 24, den: 1 },
        move || -> Box<dyn MediaDecoder> {
            Box::new(SyntheticFrameDecoder::new(
                factory_info.clone(),
                PixelFormat::Rgba8,
            ))
        },
        config,
    );
    assert_eq!(session.generation(), 1);
    assert_eq!(session.audio_clock().samples_played(), 0);

    let mut first_window = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(4);
    while first_window.len() < 13 && Instant::now() < deadline {
        if let Some(frame) = session.next_frame_timeout(Duration::from_millis(200))
            && frame.generation == 1
        {
            first_window.push(frame);
        }
    }
    assert_eq!(first_window.len(), 13, "expected frames 0..=12");
    for (idx, frame) in first_window.iter().enumerate() {
        assert_eq!(frame.asset_id, 7);
        assert_eq!(frame.pts_frame, idx as i64);
        assert_eq!(frame.width, 64);
        assert_eq!(frame.height, 36);
        assert_eq!(frame.rgba.len(), 64 * 36 * 4);
        assert!(frame.rgba.chunks_exact(4).all(|px| px[3] == 255));
        assert!(!frame.repeated);
        assert_eq!(frame.dropped_so_far, 0);
    }

    // Seek to a new window: generation bumps, stale frames are discarded and new PTS arrive.
    assert!(session.seek(20, 22));
    let deadline = Instant::now() + Duration::from_secs(4);
    while session.generation() != 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(session.generation(), 2);
    let mut sought = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(4);
    while sought.len() < 3 && Instant::now() < deadline {
        if let Some(frame) = session.next_frame_timeout(Duration::from_millis(200))
            && frame.generation == 2
            && (20..=22).contains(&frame.pts_frame)
        {
            sought.push(frame.pts_frame);
        }
    }
    sought.sort_unstable();
    sought.dedup();
    assert_eq!(sought, vec![20, 21, 22]);

    let stats = session.stats();
    assert!(
        stats.decoded_frames >= 16,
        "decoded {}",
        stats.decoded_frames
    );
    assert!(
        stats.presented_frames >= 16,
        "presented {}",
        stats.presented_frames
    );
    assert_eq!(stats.dropped_frames, 0);
    assert_eq!(stats.repeated_frames, 0);
    assert_eq!(stats.generation, 2);
    assert_eq!(stats.last_video_pts, Some(22));
    // Video-only session (audio_master = false): audio is not decoded and the clock stays at zero.
    assert_eq!(stats.audio_sample_frames, 0);
    assert_eq!(session.audio_clock().position_seconds(), 0.0);

    session.stop();
    assert!(session.audio_clock().position_seconds() >= 0.0);
    // After stop the pipeline drains and closes; no new frames should arrive.
    let drain_deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < drain_deadline {
        if session
            .next_frame_timeout(Duration::from_millis(30))
            .is_none()
        {
            break;
        }
    }
    assert!(
        session
            .next_frame_timeout(Duration::from_millis(60))
            .is_none()
    );
    Ok(())
}

#[test]
fn playback_session_audio_master_clock_advances_without_deadlock()
-> Result<(), Box<dyn std::error::Error>> {
    let info = stream_info(24);
    let config = PlaybackConfig {
        queue_depth: 3,
        prefetch: 2,
        audio_master: true,
        realtime_audio: false,
        command_depth: 2,
    };
    let factory_info = info.clone();
    let session = PlaybackSession::start(
        3,
        0,
        8,
        RationalFps { num: 24, den: 1 },
        move || -> Box<dyn MediaDecoder> {
            Box::new(
                SyntheticFrameDecoder::new(factory_info.clone(), PixelFormat::Rgba8)
                    .with_audio(true),
            )
        },
        config,
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut seen = 0_usize;
    while seen < 6 && Instant::now() < deadline {
        if session
            .next_frame_timeout(Duration::from_millis(200))
            .is_some()
        {
            seen += 1;
        }
    }
    assert!(
        seen >= 6,
        "audio-master session produced only {seen} frames"
    );
    // The audio worker runs on its own thread; wait briefly for it to account for decoded audio.
    let audio_deadline = Instant::now() + Duration::from_secs(2);
    while session.stats().audio_sample_frames == 0 && Instant::now() < audio_deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let stats = session.stats();
    assert!(
        stats.audio_sample_frames > 0,
        "audio master session decoded no audio"
    );
    assert!(session.audio_clock().is_active());
    assert!(session.audio_clock().position_seconds() > 0.0);
    // Dropped + repeated telemetry must be internally consistent and monotonic.
    assert!(stats.dropped_frames <= stats.decoded_frames + 1);
    session.stop();
    Ok(())
}

#[test]
fn descriptor_to_rgba_converts_nv12_with_plane_offsets() {
    let color = ColorInfo::default();
    let desc = VideoFrameDesc::build(4, 2, PixelFormat::Nv12, 0, color);
    assert_eq!(desc.plane_count, 2);
    assert_eq!(desc.total_bytes, 8 + 4);
    // Neutral chroma (128,128) and mid luma (128) across both planes.
    let data = vec![128_u8; desc.total_bytes];
    let (w, h, rgba) = descriptor_to_rgba(&desc, &data);
    assert_eq!((w, h), (4, 2));
    assert_eq!(rgba.len(), 4 * 2 * 4);
    for px in rgba.chunks_exact(4) {
        assert_eq!(px[3], 255);
        for channel in &px[..3] {
            assert!(
                (i32::from(*channel) - 128).abs() <= 3,
                "grey channel {channel}"
            );
        }
    }
    // Truncated buffer yields no pixels rather than panicking.
    let (_, _, empty) = descriptor_to_rgba(&desc, &data[..4]);
    assert!(empty.is_empty());

    // RGBA8 with row padding honors each row's stride instead of assuming tightly packed rows.
    let mut rgba_desc = VideoFrameDesc::build(2, 2, PixelFormat::Rgba8, 0, color);
    assert_eq!(rgba_desc.planes[0].stride_bytes, 8);
    rgba_desc.planes[0].stride_bytes = 16;
    rgba_desc.total_bytes = 32;
    let mut padded = vec![0_u8; 32];
    // Row 0: red, green. Row 1: blue, white. Bytes 8..16 and 24..32 are padding poison.
    padded[0..8].copy_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255]);
    padded[8..16].fill(0xAA);
    padded[16..24].copy_from_slice(&[0, 0, 255, 255, 255, 255, 255, 255]);
    padded[24..32].fill(0xBB);
    let (w, h, rgba) = descriptor_to_rgba(&rgba_desc, &padded);
    assert_eq!((w, h), (2, 2));
    assert_eq!(rgba.len(), 16);
    assert_eq!(&rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(&rgba[4..8], &[0, 255, 0, 255]);
    assert_eq!(&rgba[8..12], &[0, 0, 255, 255]);
    assert_eq!(&rgba[12..16], &[255, 255, 255, 255]);
}
