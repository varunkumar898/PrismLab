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
    assert!(win_media::backend_available(), "Media Foundation should start on Windows");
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
    assert!(probe.video_codec.contains("264"), "codec {}", probe.video_codec);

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
        assert!(frames > 6_000, "expected ~0.33s of AAC audio, got {frames} frames");
        let rms = (audio.samples.iter().map(|s| s * s).sum::<f32>() / audio.samples.len() as f32).sqrt();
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
