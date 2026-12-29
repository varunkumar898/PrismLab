//! Step 1 real playback tests: Media Foundation decode/encode/probe and waveOut output.
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nle_core::audio::generate_tone;
use nle_core::native::win_media::{self, WmfDecoder, WmfEncoder};
use nle_core::{
    BitDepth, CodecFamily, ContainerFormat, ExportPreset, FrameEncoder, MediaDecoder, PcmBuffer,
    RgbaImage, descriptor_to_rgba,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "prismlab_step1_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn test_preset(container: ContainerFormat, codec: CodecFamily) -> ExportPreset {
    ExportPreset {
        name: "Step1 Test 320x180p24".to_owned(),
        container,
        codec,
        bit_depth: BitDepth::Bit8,
        width: 320,
        height: 180,
        fps: 24,
        video_bitrate_kbps: 2_000,
        sample_rate: 48_000,
        channels: 2,
        color: None,
        prefer_smart_copy: false,
    }
}

fn solid_frame(width: u32, height: u32, rgb: [u8; 3]) -> RgbaImage {
    RgbaImage::new(width, height, [rgb[0], rgb[1], rgb[2], 255])
}

fn mean_pixel(image: &RgbaImage) -> [f64; 3] {
    let mut sums = [0.0_f64; 3];
    let mut count = 0_u64;
    let mut x = 0;
    while x < image.width {
        let mut y = 0;
        while y < image.height {
            let p = image.pixel(x, y);
            sums[0] += f64::from(p[0]);
            sums[1] += f64::from(p[1]);
            sums[2] += f64::from(p[2]);
            count += 1;
            y += 4;
        }
        x += 4;
    }
    if count == 0 {
        return [0.0; 3];
    }
    [
        sums[0] / count as f64,
        sums[1] / count as f64,
        sums[2] / count as f64,
    ]
}

#[test]
fn mf_hardware_inventory_and_backend_available() {
    assert!(
        win_media::backend_available(),
        "Media Foundation should start on Windows"
    );
    let inv = win_media::hardware_inventory();
    eprintln!("hardware video decoders: {:?}", inv.hardware_video_decoders);
    eprintln!("hardware video encoders: {:?}", inv.hardware_video_encoders);
    eprintln!("hardware audio encoders: {:?}", inv.hardware_audio_encoders);
}

#[test]
fn mf_encode_probe_decode_h264_with_aac_roundtrip() {
    let dir = temp_dir("h264_roundtrip");
    let path: PathBuf = dir.join("roundtrip.mp4");
    let preset = test_preset(ContainerFormat::Mp4, CodecFamily::H264);
    let tone = generate_tone(440.0, 48_000, 0.5, 0.5);
    let mut encoder = WmfEncoder::new(&path, &preset, Some((tone, 0))).expect("create encoder");
    let colors = [[200, 40, 20], [20, 180, 60], [30, 60, 200], [220, 210, 40]];
    for i in 0..8 {
        let frame = solid_frame(320, 180, colors[i % colors.len()]);
        encoder.write_frame(&frame).expect("write frame");
    }
    encoder.finish().expect("finish encode");
    assert_eq!(encoder.frames_written(), 8);
    drop(encoder);
    let size = std::fs::metadata(&path).expect("metadata").len();
    assert!(size > 1_000, "encoded file unexpectedly small: {size}");

    let probe = win_media::probe_file(&path).expect("probe encoded file");
    eprintln!("probe: {:?}", probe);
    assert!(probe.has_video, "expected video stream");
    assert_eq!(probe.stream.width, 320);
    assert_eq!(probe.stream.height, 180);
    assert_eq!(probe.stream.fps.num, 24);
    assert_eq!(probe.stream.fps.den, 1);
    assert!(
        (7..=12).contains(&probe.stream.duration_frames),
        "unexpected duration frames {}",
        probe.stream.duration_frames
    );
    assert!(
        probe.video_codec.contains("264"),
        "codec {}",
        probe.video_codec
    );

    let mut decoder = WmfDecoder::open(&path).expect("open decoder");
    eprintln!(
        "decoder hardware_path={} audio={} codec={}",
        decoder.hardware_path(),
        decoder.has_audio(),
        decoder.video_codec()
    );
    assert!(decoder.has_video());
    for (idx, expected) in [(0_i64, colors[0]), (2, colors[2]), (5, colors[1])] {
        let frame = decoder.decode_video_frame(idx).expect("decode video frame");
        assert_eq!(frame.desc.width, 320);
        assert_eq!(frame.desc.height, 180);
        assert_eq!(frame.data.len(), 320 * 180 * 3 / 2);
        let (_, _, rgba) = descriptor_to_rgba(&frame.desc, &frame.data);
        let image = RgbaImage::from_rgba(320, 180, rgba).expect("rgba image");
        let mean = mean_pixel(&image);
        for c in 0..3 {
            assert!(
                (mean[c] - f64::from(expected[c])).abs() < 30.0,
                "frame {idx} channel {c}: mean {:.1} expected {}",
                mean[c],
                expected[c]
            );
        }
    }

    if decoder.has_audio() {
        let audio = decoder.decode_all_audio().expect("decode audio");
        eprintln!(
            "decoded audio: rate={} ch={} samples={}",
            audio.sample_rate_hz,
            audio.channels,
            audio.samples.len()
        );
        assert_eq!(audio.sample_rate_hz, 48_000);
        assert_eq!(audio.channels, 2);
        let frames = audio.samples.len() / 2;
        assert!(
            frames > 6_000,
            "expected ~0.33s of AAC audio, got {frames} frames"
        );
        let rms =
            (audio.samples.iter().map(|s| s * s).sum::<f32>() / audio.samples.len() as f32).sqrt();
        eprintln!("decoded audio rms={rms:.4}");
        assert!(rms > 0.05, "decoded AAC audio is silent (rms {rms})");
    } else {
        eprintln!("note: AAC stream was not written by the sink writer on this machine");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mf_encode_hevc_roundtrip_when_available() {
    let dir = temp_dir("hevc_roundtrip");
    let path: PathBuf = dir.join("roundtrip.mov");
    let preset = test_preset(ContainerFormat::Mov, CodecFamily::Hevc);
    match WmfEncoder::new(&path, &preset, None) {
        Ok(mut encoder) => {
            for i in 0..4 {
                let frame = solid_frame(320, 180, [(i * 50) as u8, 80, 160]);
                encoder.write_frame(&frame).expect("write frame");
            }
            encoder.finish().expect("finish hevc encode");
            drop(encoder);
            assert!(std::fs::metadata(&path).expect("metadata").len() > 500);
            let probe = win_media::probe_file(&path).expect("probe hevc");
            eprintln!("HEVC probe: {:?}", probe);
            assert_eq!(probe.stream.width, 320);
            // Hardware HEVC encoders align coded height to 16px macroblock/CTU boundaries (180 -> 192).
            assert!(
                probe.stream.height == 180 || probe.stream.height == 192,
                "unexpected HEVC height {}",
                probe.stream.height
            );
            let mut decoder = WmfDecoder::open(&path).expect("open hevc decoder");
            let frame = decoder.decode_video_frame(0).expect("decode hevc frame 0");
            assert_eq!(
                frame.data.len(),
                (frame.desc.width as usize) * (frame.desc.height as usize) * 3 / 2
            );
        }
        Err(err) => {
            // HEVC encoder availability varies by SKU/GPU driver; report rather than fail.
            eprintln!("HEVC encoder not available on this machine: {err}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rgba_to_nv12_converts_primary_colors() {
    let red = solid_frame(16, 8, [255, 0, 0]);
    let nv12 = win_media::rgba_to_nv12(&red.data, 16, 8);
    assert_eq!(nv12.len(), 16 * 8 + 16 * 4);
    // BT.709 limited-range red luma ~= 63.
    let y = nv12[0];
    assert!((y as i32 - 63).abs() <= 2, "red luma {y}");
    let u = nv12[16 * 8];
    let v = nv12[16 * 8 + 1];
    assert!(u < 110, "red Cb should be low, got {u}");
    assert!(v > 220, "red Cr should be high, got {v}");

    let gray = solid_frame(16, 8, [128, 128, 128]);
    let nv12 = win_media::rgba_to_nv12(&gray.data, 16, 8);
    let y = nv12[0];
    assert!((y as i32 - 126).abs() <= 2, "gray luma {y}");
    assert!((nv12[16 * 8] as i32 - 128).abs() <= 1);
    assert!((nv12[16 * 8 + 1] as i32 - 128).abs() <= 1);
}

#[test]
fn wav_file_decode_helpers_still_available() {
    // Sanity check the in-crate WAV path used by the engine import pipeline for real audio.
    let dir = temp_dir("wav");
    let path = dir.join("tone.wav");
    let tone = generate_tone(440.0, 48_000, 0.1, 0.4);
    let wav = nle_core::audio::encode_wav_pcm16(&tone).expect("encode wav");
    std::fs::write(&path, wav).expect("write wav");
    let decoded = nle_core::audio::load_wav_file(&path).expect("load wav");
    assert_eq!(decoded.sample_rate, tone.sample_rate);
    assert_eq!(decoded.channels, tone.channels);
    assert_eq!(decoded.frames().abs_diff(tone.frames()), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(windows)]
#[test]
fn waveout_device_open_and_queue_silence() {
    use nle_core::native::win_audio::{WinAudioOutput, output_device_count};
    use nle_core::{AudioOutput, open_default_audio_output};
    let count = output_device_count();
    eprintln!("waveOut devices: {count}");
    if count == 0 {
        eprintln!("skipping: no waveOut device present");
        assert!(open_default_audio_output(48_000, 2).is_err());
        return;
    }
    let mut output: Box<dyn AudioOutput> =
        open_default_audio_output(48_000, 2).expect("open default audio output");
    eprintln!(
        "opened device '{}' at {} Hz / {} ch",
        output.device_name(),
        output.sample_rate(),
        output.channels()
    );
    let silence = vec![0.0_f32; 480 * 2];
    let mut queued = 0_usize;
    let start = Instant::now();
    while queued < 4_800 && start.elapsed() < Duration::from_millis(500) {
        let written = output.write_pcm(&silence).expect("queue silence");
        queued += written;
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(queued > 0, "no frames accepted by waveOut device");
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut played = 0_u64;
    while Instant::now() < deadline {
        played = output.played_frames();
        if played > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    eprintln!("queued {queued} frames, device reports {played} played");
    assert!(played > 0, "waveOutGetPosition never advanced");
    // Exercise direct construction + drop path as well.
    drop(output);
    let direct = WinAudioOutput::open(44_100, 1).expect("open mono 44.1k waveOut");
    drop(direct);
}

#[test]
fn pc_buffer_type_is_usable_in_step1_tests() {
    let buf = PcmBuffer {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![0.0; 480],
    };
    assert_eq!(buf.frames(), 240);
    let _ = Path::new(".");
}

#[test]
fn mf_decode_unaligned_width_no_stride_shearing() {
    let dir = temp_dir("unaligned_stride");
    let path = dir.join("split_478x270.mp4");
    let width = 478_u32;
    let height = 270_u32;
    let mut preset = test_preset(ContainerFormat::Mp4, CodecFamily::H264);
    preset.width = width;
    preset.height = height;

    let mut data = vec![0_u8; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let idx = ((y * width + x) * 4) as usize;
            let color = if x < width / 2 {
                [220_u8, 30, 30, 255]
            } else {
                [30_u8, 40, 220, 255]
            };
            data[idx..idx + 4].copy_from_slice(&color);
        }
    }
    let split_frame = RgbaImage::from_rgba(width, height, data).expect("split frame");

    let mut encoder = WmfEncoder::new(&path, &preset, None).expect("create unaligned encoder");
    for _ in 0..6 {
        encoder
            .write_frame(&split_frame)
            .expect("write split frame");
    }
    encoder.finish().expect("finish unaligned encode");
    drop(encoder);

    let mut decoder = WmfDecoder::open(&path).expect("open unaligned mp4");
    let frame = decoder.decode_video_frame(2).expect("decode split frame");
    let (_, _, rgba) = descriptor_to_rgba(&frame.desc, &frame.data);
    let decoded = RgbaImage::from_rgba(frame.desc.width, frame.desc.height, rgba).expect("rgba");
    let w = decoded.width;
    let h = decoded.height;

    // Sample top, middle, and bottom on both halves: any stride shearing or UV offset bug
    // smears the vertical seam or turns the top row green.
    for sy in [8_u32, h / 2, h.saturating_sub(12)] {
        let left = decoded.pixel(w / 4, sy);
        let right = decoded.pixel((w * 3) / 4, sy);
        assert!(
            left[0] > 160 && left[1] < 90 && left[2] < 90,
            "left half sheared/tinted at y={sy}: {left:?} (decoded {w}x{h})"
        );
        assert!(
            right[2] > 160 && right[0] < 90 && right[1] < 90,
            "right half sheared/tinted at y={sy}: {right:?} (decoded {w}x{h})"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

/// Task 2.2 & 2.3: verifies bounded LRU frame caching on `FfmpegRenderSource` and real
/// background `PlaybackSession` lifecycle wired into `EditorEngine`.
#[test]
fn lru_frame_cache_and_engine_playback_session_on_real_mp4() {
    let dir = temp_dir("task22_23");
    let path = dir.join("playback_test.mp4");
    let preset = test_preset(ContainerFormat::Mp4, CodecFamily::H264);
    let mut encoder = WmfEncoder::new(&path, &preset, None).expect("create encoder");
    let colors = [[210, 40, 30], [30, 190, 60], [30, 50, 210]];
    for i in 0..12 {
        encoder
            .write_frame(&solid_frame(320, 180, colors[i % colors.len()]))
            .expect("write frame");
    }
    encoder.finish().expect("finish encode");
    drop(encoder);

    let mut engine = nle_core::EditorEngine::new_empty().expect("create engine");
    assert_eq!(
        engine.import_media_paths(std::slice::from_ref(&path)).len(),
        1
    );
    let asset_id = engine.snapshot().project.media_pool[0].id;
    assert!(engine.append_media_asset(asset_id, 1, None).is_some());

    // Task 2.2: first decode is a cache miss, repeat decode is a cache hit.
    let _ = engine
        .clip_thumbnail(asset_id, 0, 160, 90)
        .expect("first decode");
    let (hits_before, misses_before) = engine.preview_cache_stats();
    assert!(misses_before >= 1);
    let _ = engine
        .clip_thumbnail(asset_id, 0, 160, 90)
        .expect("cached decode");
    let (hits_after, _) = engine.preview_cache_stats();
    assert!(hits_after > hits_before, "expected LRU cache hit");

    // Task 2.3: TogglePlayPause starts a real background PlaybackSession and advances playhead.
    engine.set_playhead(0);
    engine.apply_action(nle_core::Action::TogglePlayPause);
    assert!(
        engine.is_using_playback_session(),
        "expected PlaybackSession to start for real MP4 clip"
    );
    let mut advanced = false;
    for _ in 0..100 {
        let _ = engine.poll_playback(Duration::from_millis(16));
        if engine.snapshot().project.timeline.playhead_frame > 0 {
            advanced = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert!(advanced, "expected PlaybackSession to advance playhead");
    engine.apply_action(nle_core::Action::TogglePlayPause);
    assert!(!engine.is_using_playback_session());

    let _ = std::fs::remove_dir_all(&dir);
}

/// Task 2.4 & 2.5: linked video+audio placement, real PCM waveforms (silence when empty,
/// non-zero peaks on real tone), and loop toggle.
#[test]
fn linked_audio_clip_real_waveform_and_loop_state() {
    let dir = temp_dir("task24_25");
    let path = dir.join("av_clip.mp4");
    let preset = test_preset(ContainerFormat::Mp4, CodecFamily::H264);
    let tone = generate_tone(440.0, 48_000, 0.5, 0.6);
    let mut encoder = WmfEncoder::new(&path, &preset, Some((tone, 0))).expect("create AV encoder");
    for _ in 0..12 {
        encoder
            .write_frame(&solid_frame(320, 180, [100, 140, 200]))
            .expect("write frame");
    }
    encoder.finish().expect("finish encode");
    drop(encoder);

    // Empty project has honest zero waveform (no fake sine wave).
    let mut engine = nle_core::EditorEngine::new_empty().expect("create engine");
    assert!(
        engine
            .compute_waveform_summary(32)
            .iter()
            .all(|&v| v == 0.0),
        "empty project waveform must be silence (0.0)"
    );

    assert_eq!(
        engine.import_media_paths(std::slice::from_ref(&path)).len(),
        1
    );
    let asset = engine.snapshot().project.media_pool[0].clone();
    assert!(asset.has_audio, "encoded MP4 should carry audio");

    // Appending video+audio onto Video 1 must also place linked green clip onto Audio 1.
    assert!(engine.append_media_asset(asset.id, 1, None).is_some());
    let snap = engine.snapshot();
    let v1 = snap
        .project
        .timeline
        .tracks
        .iter()
        .find(|t| t.kind == nle_core::TrackKind::Video)
        .expect("expected Video 1 track");
    let a1 = snap
        .project
        .timeline
        .tracks
        .iter()
        .find(|t| t.kind == nle_core::TrackKind::Audio)
        .expect("expected Audio 1 track");
    assert_eq!(v1.clips.len(), 1);
    assert_eq!(a1.clips.len(), 1);
    assert!(
        snap.waveform_samples.iter().any(|&v| v > 0.1),
        "expected real non-zero PCM waveform peaks from decoded AAC audio"
    );

    // Loop toggle persists cleanly.
    assert!(!engine.is_looping());
    engine.set_loop(true);
    assert!(engine.is_looping());

    let _ = std::fs::remove_dir_all(&dir);
}

/// Phase 6 Done-when: queues a real MP4/H.264 export from real project media through RenderQueue
/// (atomic temp file -> rename on Windows WMF fallback) and confirms resolution/fps/duration.
#[test]
fn render_queue_exports_real_mp4_and_verifies_probe() {
    let dir = temp_dir("phase6_export");
    let png_path = dir.join("frame_src.png");
    let out_path = dir.join("exported.mp4");
    nle_core::images::save_image_file(
        &png_path,
        &solid_frame(320, 180, [40, 160, 220]),
        nle_core::ImageFormat::Png,
    )
    .expect("write source PNG");

    let mut engine = nle_core::EditorEngine::new_empty_named("Phase6Export").expect("engine");
    assert_eq!(
        engine
            .import_media_paths(std::slice::from_ref(&png_path))
            .len(),
        1
    );
    let aid = engine.snapshot().project.media_pool[0].id;
    assert!(engine.append_media_asset(aid, 1, None).is_some());

    let job = nle_core::ExportJob {
        label: "Phase6 H264".to_owned(),
        project: (*engine.snapshot().project).clone(),
        preset: test_preset(ContainerFormat::Mp4, CodecFamily::H264),
        output: out_path.clone(),
        start_frame: 0,
        end_frame: 7,
        source_mode: nle_core::ExportSourceMode::Media,
    };
    let job_id = engine.queue_export(job).expect("queue export");
    let mut finished = false;
    for _ in 0..200 {
        if let Some(status) = engine
            .render_queue()
            .all_jobs()
            .into_iter()
            .find(|j| j.id == job_id)
            && matches!(
                status.state,
                nle_core::JobState::Done | nle_core::JobState::Failed
            )
        {
            assert_eq!(
                status.state,
                nle_core::JobState::Done,
                "err: {:?}",
                status.error
            );
            finished = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(finished, "export job should finish");
    assert!(out_path.is_file(), "exported mp4 must exist");
    let probe = win_media::probe_file(&out_path).expect("probe exported mp4");
    assert_eq!(probe.stream.width, 320);
    assert_eq!(probe.stream.height, 180);
    assert!(
        probe.stream.duration_frames >= 7,
        "got {}f",
        probe.stream.duration_frames
    );

    let _ = std::fs::remove_dir_all(&dir);
}
