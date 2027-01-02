//! Phase 5 tests: WAV encode/decode, PCM conform/mixdown/timeline mix, real DSP (biquad EQ,
//! gain, fades, DC removal, normalize, limiter, meters, waveform peaks), paced audio playback
//! worker against the audio-master clock, export preset validation/persistence, strict Smart
//! Copy gating, timeline frame rendering and the bounded render queue (PNG sequence, progress,
//! failure reporting, queued/running cancellation, engine submission).

// Test assertions intentionally use `.expect("message")` for readable failure locations.
#![allow(clippy::expect_used)]

use nle_core::audio::{
    AudioError, BiquadCoeffs, FilterKind, PcmBuffer, apply_fades, apply_gain, encode_wav_pcm16,
    generate_tone, limit_peak, load_wav_file, mix_timeline_audio, normalize_peak, parse_wav,
    pcm_peaks_f32, peak_db, remove_dc_offset, rms_db, soft_clip, spawn_audio_playback,
};
use nle_core::export::{
    ExportError, ExportJob, ExportPreset, ExportSourceMode, JobState, RenderQueue, RenderSource,
    SyntheticRenderSource, render_timeline_frame, smart_copy_check,
};
use nle_core::images::load_image_file;
use nle_core::playback::AudioClock;
use nle_core::{
    BitDepth, Clip, CodecFamily, ColorGrade, ColorInfo, ColorPrimaries, ContainerFormat,
    EditorEngine, MediaAsset, Project, RationalFps, Timeline, Track, TrackKind,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "prismlab_p5_{tag}_{}_{counter}",
        std::process::id()
    ));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn approx(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn mono_buffer(samples: Vec<f32>, rate: u32) -> PcmBuffer {
    PcmBuffer {
        sample_rate: rate,
        channels: 1,
        samples,
    }
}

fn mono_sine(freq_hz: f32, rate: u32, seconds: f32, amplitude: f32) -> PcmBuffer {
    let sr = rate.max(1);
    let frames = (seconds * sr as f32).round() as usize;
    let samples = (0..frames)
        .map(|i| (i as f32 / sr as f32 * freq_hz * std::f32::consts::TAU).sin() * amplitude)
        .collect();
    mono_buffer(samples, rate)
}

fn rms_tail(buffer: &PcmBuffer) -> f32 {
    let samples = &buffer.samples[buffer.samples.len() / 2..];
    let sum: f64 = samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    (sum / samples.len().max(1) as f64).sqrt() as f32
}

fn wav_bytes(format: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
    let block_align = channels.max(1) * bits.div_ceil(8);
    let byte_rate = rate * u32::from(block_align);
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36_u32 + data.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&format.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

fn png_preset(
    name: &str,
    width: u32,
    height: u32,
    fps: u32,
    prefer_smart_copy: bool,
) -> ExportPreset {
    ExportPreset {
        name: name.to_owned(),
        container: ContainerFormat::PngSequence,
        codec: CodecFamily::Raw,
        bit_depth: BitDepth::Bit8,
        width,
        height,
        fps,
        video_bitrate_kbps: 1_000,
        sample_rate: 48_000,
        channels: 2,
        color: None,
        prefer_smart_copy,
    }
}

fn png_job(project: &Project, dir: &Path, start_frame: i64, end_frame: i64) -> ExportJob {
    let frames = end_frame
        .saturating_sub(start_frame)
        .saturating_add(1)
        .max(1);
    ExportJob {
        label: format!("PNG {frames} frames"),
        project: project.clone(),
        preset: png_preset("PNG Test", 32, 18, 24, false),
        output: dir.to_path_buf(),
        start_frame,
        end_frame,
        source_mode: ExportSourceMode::Synthetic,
    }
}

fn sample_view(snapshot: &std::sync::Arc<Project>) -> Project {
    (**snapshot).clone()
}

#[test]
fn wav_roundtrip_and_malformed_inputs() -> Result<(), Box<dyn std::error::Error>> {
    let buffer = PcmBuffer {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![-1.0, -0.5, 0.0, 0.25, 0.5, 1.0, 2.0, -2.0],
    };
    let bytes = encode_wav_pcm16(&buffer)?;
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"fmt ");
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(bytes.len(), 44 + 8 * 2);
    let parsed = parse_wav(&bytes)?;
    assert_eq!(parsed.sample_rate, 48_000);
    assert_eq!(parsed.channels, 2);
    assert_eq!(parsed.samples.len(), 8);
    for (idx, (got, want)) in parsed
        .samples
        .iter()
        .zip([-1.0_f32, -0.5, 0.0, 0.25, 0.5, 1.0, 1.0, -1.0])
        .enumerate()
    {
        assert!(
            approx(*got, want, 1.0 / 32_768.0),
            "sample {idx}: {got} vs {want}"
        );
    }
    assert_eq!(parsed.frames(), 4);
    assert!(approx(
        parsed.duration_seconds() as f32,
        4.0 / 48_000.0,
        1e-7
    ));

    // Invalid buffers are rejected before writing.
    let bad_channels = PcmBuffer {
        sample_rate: 48_000,
        channels: 0,
        samples: vec![0.0; 4],
    };
    assert!(matches!(
        encode_wav_pcm16(&bad_channels),
        Err(AudioError::InvalidFormat(_))
    ));
    let bad_rate = PcmBuffer {
        sample_rate: 0,
        channels: 2,
        samples: vec![0.0; 4],
    };
    assert!(matches!(
        encode_wav_pcm16(&bad_rate),
        Err(AudioError::InvalidFormat(_))
    ));

    // File round-trip and I/O errors.
    let dir = temp_dir("wav")?;
    let path = dir.join("tone.wav");
    fs::write(&path, &bytes)?;
    let loaded = load_wav_file(&path)?;
    assert_eq!(loaded.sample_rate, 48_000);
    assert_eq!(loaded.samples.len(), 8);
    assert!(matches!(
        load_wav_file(&dir.join("missing.wav")),
        Err(AudioError::Io(_))
    ));

    // 8/24/32-bit PCM and 32-bit float WAV decoding.
    let u8_wav = wav_bytes(1, 1, 8_000, 8, &[128, 255, 0]);
    let u8_buf = parse_wav(&u8_wav)?;
    assert_eq!(u8_buf.channels, 1);
    assert!(approx(u8_buf.samples[0], 0.0, 1e-6));
    assert!(approx(u8_buf.samples[1], 127.0 / 128.0, 1e-6));
    assert!(approx(u8_buf.samples[2], -1.0, 1e-6));
    // 24-bit: +0.5 and -0.25.
    let mut pcm24 = Vec::new();
    for v in [4_194_304_i32, -2_097_152, 0] {
        let b = v.to_le_bytes();
        pcm24.extend_from_slice(&b[0..3]);
    }
    let buf24 = parse_wav(&wav_bytes(1, 2, 48_000, 24, &pcm24))?;
    assert_eq!(buf24.samples.len(), 3);
    assert!(approx(buf24.samples[0], 0.5, 1e-6));
    assert!(approx(buf24.samples[1], -0.25, 1e-6));
    // 32-bit PCM.
    let pcm32: Vec<u8> = (-1_073_741_824_i32).to_le_bytes().to_vec();
    let buf32 = parse_wav(&wav_bytes(1, 1, 48_000, 32, &pcm32))?;
    assert!(approx(buf32.samples[0], -0.5, 1e-6));
    // IEEE float32 with a NaN is sanitised to zero.
    let mut float_data = Vec::new();
    float_data.extend_from_slice(&0.25_f32.to_le_bytes());
    float_data.extend_from_slice(&f32::NAN.to_le_bytes());
    let fbuf = parse_wav(&wav_bytes(3, 1, 48_000, 32, &float_data))?;
    assert!(approx(fbuf.samples[0], 0.25, 1e-6));
    assert!(approx(fbuf.samples[1], 0.0, 1e-6));
    // IEEE float64.
    let f64buf = parse_wav(&wav_bytes(3, 1, 48_000, 64, &(-0.75_f64).to_le_bytes()))?;
    assert!(approx(f64buf.samples[0], -0.75, 1e-6));

    // Malformed / unsupported inputs.
    assert!(matches!(parse_wav(&[]), Err(AudioError::InvalidFormat(_))));
    assert!(matches!(
        parse_wav(b"RIFF"),
        Err(AudioError::InvalidFormat(_))
    ));
    assert!(matches!(
        parse_wav(b"XXXX\0\0\0\0WAVE"),
        Err(AudioError::InvalidFormat(_))
    ));
    assert!(parse_wav(&wav_bytes(1, 1, 48_000, 16, &[])).is_ok());
    // Truncated data chunk.
    let mut truncated = bytes.clone();
    truncated.truncate(bytes.len() - 3);
    assert!(matches!(
        parse_wav(&truncated),
        Err(AudioError::InvalidFormat(_))
    ));
    // Unsupported compression tag (ADPCM = 2).
    assert!(matches!(
        parse_wav(&wav_bytes(2, 1, 48_000, 16, &[0, 0, 0, 0])),
        Err(AudioError::Unsupported(_))
    ));
    // Unsupported bit depth.
    assert!(matches!(
        parse_wav(&wav_bytes(1, 1, 48_000, 12, &[0, 0, 0, 0])),
        Err(AudioError::Unsupported(_))
    ));
    // Float with non-float bit depth.
    assert!(matches!(
        parse_wav(&wav_bytes(3, 1, 48_000, 16, &[0, 0, 0, 0])),
        Err(AudioError::Unsupported(_))
    ));
    // Invalid channels / rate.
    assert!(matches!(
        parse_wav(&wav_bytes(1, 0, 48_000, 16, &[0, 0])),
        Err(AudioError::InvalidFormat(_))
    ));
    assert!(matches!(
        parse_wav(&wav_bytes(1, 1, 0, 16, &[0, 0])),
        Err(AudioError::InvalidFormat(_))
    ));
    // Missing format chunk.
    let mut no_fmt = bytes.clone();
    no_fmt[12..16].copy_from_slice(b"junk");
    assert!(matches!(
        parse_wav(&no_fmt),
        Err(AudioError::InvalidFormat(_))
    ));
    // Missing data chunk.
    let mut no_data = bytes.clone();
    no_data[36..40].copy_from_slice(b"junk");
    assert!(matches!(
        parse_wav(&no_data),
        Err(AudioError::InvalidFormat(_))
    ));
    // Truncated fmt chunk (declared size 16 but file cut short).
    let mut tiny_fmt = wav_bytes(1, 1, 48_000, 16, &[]);
    tiny_fmt.truncate(20);
    assert!(matches!(
        parse_wav(&tiny_fmt),
        Err(AudioError::InvalidFormat(_))
    ));

    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn pcm_conform_mixdown_and_timeline_mix() -> Result<(), Box<dyn std::error::Error>> {
    let stereo = PcmBuffer {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![1.0, 3.0, 2.0, 4.0],
    };
    assert_eq!(stereo.to_mono(), vec![2.0, 3.0]);
    assert_eq!(stereo.frames(), 2);
    assert!(!stereo.is_empty());
    assert!(approx(
        stereo.duration_seconds() as f32,
        2.0 / 48_000.0,
        1e-7
    ));
    let mono = mono_buffer(vec![1.0, 2.0], 48_000);
    assert_eq!(mono.to_mono(), vec![1.0, 2.0]);

    // Identity conform returns the buffer untouched.
    assert_eq!(stereo.conform(48_000, 2), stereo);
    // Upsampling 48k -> 96k doubles the frame count with linear interpolation.
    let up = stereo.conform(96_000, 2);
    assert_eq!(up.sample_rate, 96_000);
    assert_eq!(up.channels, 2);
    assert_eq!(up.frames(), 4);
    assert!(approx(up.samples[0], 1.0, 1e-6));
    assert!(approx(up.samples[1], 3.0, 1e-6));
    assert!(approx(up.samples[2], 1.5, 1e-6));
    assert!(approx(up.samples[3], 3.5, 1e-6));
    assert!(approx(up.samples[4], 2.0, 1e-6));
    assert!(approx(up.samples[6], 2.0, 1e-6));
    assert!(approx(up.samples[7], 4.0, 1e-6));
    // Stereo -> mono takes the left channel; mono -> stereo duplicates.
    let down = stereo.conform(48_000, 1);
    assert_eq!(down.channels, 1);
    assert_eq!(down.samples, vec![1.0, 2.0]);
    let wide = stereo.conform(48_000, 4);
    assert_eq!(wide.channels, 4);
    assert_eq!(wide.frames(), 2);
    assert_eq!(wide.samples, vec![1.0, 3.0, 0.0, 0.0, 2.0, 4.0, 0.0, 0.0]);
    let mono_to_stereo = mono.conform(48_000, 2);
    assert_eq!(mono_to_stereo.samples, vec![1.0, 1.0, 2.0, 2.0]);
    // Downsampling 48k -> 24k halves the frames.
    let lower = stereo.conform(24_000, 2);
    assert_eq!(lower.sample_rate, 24_000);
    assert_eq!(lower.frames(), 1);
    // Empty buffers conform to an empty buffer with the target format.
    let empty = PcmBuffer::default().conform(44_100, 2);
    assert_eq!(empty.sample_rate, 44_100);
    assert_eq!(empty.channels, 2);
    assert!(empty.is_empty());

    // soft_clip: transparent below the 0.8 knee, smooth bounded compression above it.
    assert!(approx(soft_clip(0.5), 0.5, 1e-7));
    assert!(approx(soft_clip(-0.8), -0.8, 1e-7));
    assert!(soft_clip(1.0) > 0.9 && soft_clip(1.0) < 1.0);
    assert!(approx(soft_clip(1.0), -soft_clip(-1.0), 1e-7));
    assert!(approx(soft_clip(1.0), 0.8 + 0.2 * (1.0_f32).tanh(), 1e-6));
    assert!(soft_clip(1_000.0) <= 1.0 && soft_clip(1_000.0) >= 0.999);
    assert!(soft_clip(0.9) > soft_clip(0.85));

    // Timeline mix: 24 fps, one audio clip covering frame 0..24 at asset 1 -> 1 s of audio.
    let make_clip = |start_frame: i64, duration_frames: i64, source_in_frame: i64| Clip {
        id: 900,
        asset_id: Some(1),
        linked_clip_id: None,
        title_text: None,
        name: "Tone".to_owned(),
        track_id: 2,
        start_frame,
        duration_frames,
        source_in_frame,
        color_hex: "#3b82f6".to_owned(),
        grade: ColorGrade::default(),
        transform: nle_core::model::ClipTransform::default(),
        keyframes: Vec::new(),
        selected_lut: None,
        transition_spec: None,
        node_graph: None,
    };
    let make_project = |clips: Vec<Clip>, muted: bool| Project {
        schema_version: nle_core::model::PROJECT_SCHEMA_VERSION,
        name: "Mix Test".to_owned(),
        media_pool: Vec::new(),
        timeline: Timeline {
            name: "T1".to_owned(),
            fps: 24,
            playhead_frame: 0,
            mark_in: None,
            mark_out: None,
            tracks: vec![
                Track {
                    id: 1,
                    name: "V1".to_owned(),
                    kind: TrackKind::Video,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: Vec::new(),
                },
                Track {
                    id: 2,
                    name: "A1".to_owned(),
                    kind: TrackKind::Audio,
                    muted,
                    solo: false,
                    locked: false,
                    clips,
                },
            ],
            markers: Vec::new(),
            transitions: Vec::new(),
        },
        lut_path: None,
        selected_lut: None,
        extra_timelines: Vec::new(),
        active_timeline_idx: 0,
        active_version_id: "main".to_owned(),
        active_version_label: "Main".to_owned(),
        owner_label: None,
        host_id: "Host".to_owned(),
    };
    let full_tone = PcmBuffer {
        sample_rate: 48_000,
        channels: 1,
        samples: vec![0.5_f32; 48_000],
    };
    let mut media = HashMap::new();
    media.insert(1_u64, full_tone);

    let project = make_project(vec![make_clip(0, 24, 0)], false);
    let mixed = mix_timeline_audio(&project, &media, 48_000, 2);
    assert_eq!(mixed.sample_rate, 48_000);
    assert_eq!(mixed.channels, 2);
    assert_eq!(mixed.frames(), 48_000);
    assert!(
        mixed.samples.iter().all(|s| approx(*s, 0.5, 1e-6)),
        "mixed tone should be constant 0.5"
    );

    // Muted track contributes silence.
    let muted_project = make_project(vec![make_clip(0, 24, 0)], true);
    let silent = mix_timeline_audio(&muted_project, &media, 48_000, 2);
    assert_eq!(silent.frames(), 48_000);
    assert!(silent.samples.iter().all(|s| *s == 0.0));

    // A clip starting at frame 12 covers only the second half; the first half is silence.
    let late_project = make_project(vec![make_clip(12, 12, 0)], false);
    let late = mix_timeline_audio(&late_project, &media, 48_000, 2);
    assert_eq!(late.frames(), 48_000);
    // Interleaved stereo: frame 24_000 (0.5 s) starts at sample index 24_000 * 2 = 48_000.
    assert!(late.samples[..48_000].iter().all(|s| *s == 0.0));
    assert!(late.samples[48_000..].iter().all(|s| approx(*s, 0.5, 1e-6)));
    // The mix is clamped/soft-clipped into [-1, 1].
    assert!(late.samples.iter().all(|s| (-1.0..=1.0).contains(s)));

    // Missing asset audio is skipped silently; 44.1k source is conformed to 48k.
    let missing = mix_timeline_audio(
        &make_project(vec![make_clip(0, 24, 0)], false),
        &HashMap::new(),
        48_000,
        2,
    );
    assert!(missing.samples.iter().all(|s| *s == 0.0));
    let source44 = PcmBuffer {
        sample_rate: 44_100,
        channels: 1,
        samples: vec![0.25_f32; 44_100],
    };
    let mut media44 = HashMap::new();
    media44.insert(1_u64, source44);
    let conformed_mix = mix_timeline_audio(
        &make_project(vec![make_clip(0, 24, 0)], false),
        &media44,
        48_000,
        2,
    );
    assert_eq!(conformed_mix.frames(), 48_000);
    // 44.1k -> 48k resampling yields ~48k frames; interpolated constant stays 0.25.
    assert!(
        conformed_mix.samples[..90_000]
            .iter()
            .all(|s| approx(*s, 0.25, 1e-4))
    );
    assert!(
        conformed_mix.samples[47_000 * 2..]
            .iter()
            .all(|s| approx(*s, 0.25, 1e-4))
    );
    Ok(())
}

#[test]
fn dsp_filters_gain_fades_dc_normalize_limiter_and_meters() {
    // Tone: 1 kHz, 48 kHz, 0.1 s, amplitude 0.5 -> 4800 stereo frames.
    let tone = generate_tone(1_000.0, 48_000, 0.1, 0.5);
    assert_eq!(tone.sample_rate, 48_000);
    assert_eq!(tone.channels, 2);
    assert_eq!(tone.frames(), 4_800);
    assert_eq!(tone.samples.len(), 9_600);
    assert!(tone.samples.iter().all(|s| s.abs() <= 0.5 + 1e-6));
    // Peak of a 1 kHz sine sampled at 48 kHz hits exactly 0.5 (48 samples/cycle).
    assert!(
        approx(peak_db(&tone), 20.0 * 0.5_f32.log10(), 0.05),
        "peak_db {}",
        peak_db(&tone)
    );
    // RMS of a sine is amplitude / sqrt(2) -> -9.03 dBFS.
    assert!(
        approx(
            rms_db(&tone),
            20.0 * (0.5_f32 / 2.0_f32.sqrt()).log10(),
            0.1
        ),
        "rms_db {}",
        rms_db(&tone)
    );
    let silence = mono_buffer(vec![0.0; 100], 48_000);
    assert_eq!(peak_db(&silence), -120.0);
    assert_eq!(rms_db(&silence), -120.0);
    assert_eq!(rms_db(&PcmBuffer::default()), -120.0);
    // Zero-duration tone is empty.
    assert!(generate_tone(440.0, 48_000, 0.0, 1.0).is_empty());

    // Real f32 waveform peaks: non-empty, bounded, and scaled to 10 requested bins.
    let peaks = pcm_peaks_f32(&tone, 10);
    assert_eq!(peaks.len(), 10);
    assert!(
        peaks.iter().all(|p| *p > 0.2 && *p <= 0.5 + 1e-6),
        "peaks {peaks:?}"
    );
    assert!(pcm_peaks_f32(&tone, 0).is_empty());
    assert!(pcm_peaks_f32(&PcmBuffer::default(), 8).is_empty());
    // More bins than frames yields one bin per frame (chunk size clamps to 1).
    let tiny = mono_buffer(vec![0.1, -0.9, 0.3], 48_000);
    let tiny_peaks = pcm_peaks_f32(&tiny, 16);
    assert_eq!(tiny_peaks.len(), 3);
    assert!(approx(tiny_peaks[1], 0.9, 1e-6));

    // Gain.
    let mut gained = tone.clone();
    apply_gain(&mut gained, 0.5);
    assert!(approx(peak_db(&gained), peak_db(&tone) - 6.0206, 0.1));
    let before_nan = gained.clone();
    apply_gain(&mut gained, f32::NAN);
    assert_eq!(gained, before_nan);

    // Fades: linear in over 4 frames and out over 5 frames of a 10-frame DC buffer.
    let mut faded = mono_buffer(vec![1.0; 10], 48_000);
    apply_fades(&mut faded, 4, 5);
    let expected = [0.0_f32, 0.25, 0.5, 0.75, 1.0, 0.8, 0.6, 0.4, 0.2, 0.0];
    for (i, want) in expected.iter().enumerate() {
        assert!(
            approx(faded.samples[i], *want, 1e-6),
            "fade frame {i}: {}",
            faded.samples[i]
        );
    }
    // Fade longer than the buffer clamps to the buffer length.
    let mut over_faded = mono_buffer(vec![1.0; 4], 48_000);
    apply_fades(&mut over_faded, 100, 100);
    assert!(approx(over_faded.samples[0], 0.0, 1e-6));
    assert!(approx(over_faded.samples[3], 0.0, 1e-6));
    let mut empty = PcmBuffer::default();
    apply_fades(&mut empty, 10, 10);
    assert!(empty.is_empty());

    // DC offset removal works per channel.
    let mut dc = PcmBuffer {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![1.0, 0.1, 1.0, 0.3, 1.0, 0.2, 1.0, 0.2],
    };
    remove_dc_offset(&mut dc);
    for frame in dc.samples.chunks_exact(2) {
        assert!(approx(frame[0], 0.0, 1e-6));
    }
    let right: Vec<f32> = dc.samples.chunks_exact(2).map(|f| f[1]).collect();
    assert!(approx(right[0], -0.1, 1e-6));
    assert!(approx(right[1], 0.1, 1e-6));
    assert!(approx(right[2], 0.0, 1e-6));
    assert!(approx(right[3], 0.0, 1e-6));

    // Normalize and hard limiter.
    let mut norm = mono_buffer(vec![-0.25, 0.5, -0.125], 48_000);
    normalize_peak(&mut norm, 1.0);
    assert!(approx(norm.samples[0], -0.5, 1e-6));
    assert!(approx(norm.samples[1], 1.0, 1e-6));
    assert!(approx(norm.samples[2], -0.25, 1e-6));
    // Target above 1.0 is clamped to 1.0; silent buffers are left untouched.
    let mut norm2 = mono_buffer(vec![0.25], 48_000);
    normalize_peak(&mut norm2, 99.0);
    assert!(approx(norm2.samples[0], 1.0, 1e-6));
    let mut silent_buf = mono_buffer(vec![0.0, 0.0], 48_000);
    normalize_peak(&mut silent_buf, 1.0);
    assert_eq!(silent_buf.samples, vec![0.0, 0.0]);
    let mut limited = mono_buffer(vec![-2.0, 0.3, 2.0, -0.5], 48_000);
    limit_peak(&mut limited, 0.5);
    assert_eq!(limited.samples, vec![-0.5, 0.3, 0.5, -0.5]);
    let mut limited_neg = mono_buffer(vec![-2.0, 2.0], 48_000);
    limit_peak(&mut limited_neg, -0.25);
    assert_eq!(limited_neg.samples, vec![-0.25, 0.25]);

    // Biquad design is finite for all filter kinds, including extreme inputs.
    for kind in [
        FilterKind::LowPass,
        FilterKind::HighPass,
        FilterKind::PeakEq,
    ] {
        let c = BiquadCoeffs::design(kind, 48_000, 1_000.0, 0.707, 6.0);
        assert!(
            [c.b0, c.b1, c.b2, c.a1, c.a2].iter().all(|v| v.is_finite()),
            "{kind:?} {c:?}"
        );
        let extreme = BiquadCoeffs::design(kind, 0, -50.0, -3.0, 1_000.0);
        assert!(
            [extreme.b0, extreme.b1, extreme.b2, extreme.a1, extreme.a2]
                .iter()
                .all(|v| v.is_finite())
        );
    }
    // Low-pass passes DC with unity gain after settling.
    let lp = BiquadCoeffs::design(FilterKind::LowPass, 48_000, 500.0, 0.707, 0.0);
    let mut dc_signal = mono_buffer(vec![1.0; 4_800], 48_000);
    lp.process(&mut dc_signal);
    let tail: Vec<f32> = dc_signal.samples[4_000..].to_vec();
    assert!(
        tail.iter().all(|v| approx(*v, 1.0, 0.01)),
        "low-pass DC tail {:?}",
        &tail[..5]
    );
    // High-pass removes DC.
    let hp = BiquadCoeffs::design(FilterKind::HighPass, 48_000, 500.0, 0.707, 0.0);
    let mut dc_signal = mono_buffer(vec![1.0; 4_800], 48_000);
    hp.process(&mut dc_signal);
    assert!(dc_signal.samples[4_000..].iter().all(|v| v.abs() < 0.01));
    // Low-pass passes 100 Hz while attenuating 10 kHz.
    let mut low_tone = mono_sine(100.0, 48_000, 0.2, 0.5);
    let mut high_tone = mono_sine(10_000.0, 48_000, 0.2, 0.5);
    lp.process(&mut low_tone);
    lp.process(&mut high_tone);
    assert!(
        rms_tail(&low_tone) > 0.3,
        "100 Hz rms {}",
        rms_tail(&low_tone)
    );
    assert!(
        rms_tail(&high_tone) < 0.03,
        "10 kHz rms {}",
        rms_tail(&high_tone)
    );
    // Peak EQ (+6 dB at 1 kHz) boosts a 1 kHz sine.
    let mut eq_tone = mono_sine(1_000.0, 48_000, 0.2, 0.25);
    let dry_rms = rms_tail(&eq_tone);
    let peak = BiquadCoeffs::design(FilterKind::PeakEq, 48_000, 1_000.0, 1.0, 6.0);
    peak.process(&mut eq_tone);
    assert!(
        rms_tail(&eq_tone) > dry_rms * 1.5,
        "EQ rms {} vs {}",
        rms_tail(&eq_tone),
        dry_rms
    );
    // Noise-like input stays finite through a stereo filter chain.
    let mut stereo_tone = generate_tone(440.0, 48_000, 0.05, 0.6);
    lp.process(&mut stereo_tone);
    hp.process(&mut stereo_tone);
    assert!(stereo_tone.samples.iter().all(|v| v.is_finite()));
}

#[test]
fn audio_playback_worker_paces_sink_and_advances_clock() {
    let frames_total = 2_400_usize; // 50 ms at 48 kHz
    let tone = generate_tone(440.0, 48_000, frames_total as f32 / 48_000.0, 0.4);
    assert_eq!(tone.frames(), frames_total);
    let clock = Arc::new(AudioClock::new(48_000, 2));
    let sink_state = Arc::new(Mutex::new((0_usize, 0_u32, 0_u16, 0_u32)));
    let state_for_sink = Arc::clone(&sink_state);
    let sink = Box::new(move |slice: &[f32], rate: u32, ch: u16| {
        let frames = slice.len() / usize::from(ch.max(1));
        let mut guard = state_for_sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.0 += frames;
        guard.1 = rate;
        guard.2 = ch;
        guard.3 += 1;
    });
    let mut handle = spawn_audio_playback(tone.clone(), Arc::clone(&clock), 0, Some(sink));
    assert!(clock.is_active());
    let deadline = Instant::now() + Duration::from_secs(5);
    while clock.samples_played() < frames_total as u64 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    // Give the final chunk callback a moment to finish accounting.
    let sink_deadline = Instant::now() + Duration::from_secs(1);
    while sink_state.lock().unwrap_or_else(PoisonError::into_inner).0 < frames_total
        && Instant::now() < sink_deadline
    {
        std::thread::sleep(Duration::from_millis(2));
    }
    handle.stop();
    let (sunk_frames, rate, channels, chunks) =
        *sink_state.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(sunk_frames, frames_total);
    assert_eq!(rate, 48_000);
    assert_eq!(channels, 2);
    assert_eq!(chunks, 5, "2400 frames / 480-frame (10 ms) chunks");
    assert_eq!(clock.samples_played(), frames_total as u64);
    assert!(approx(clock.position_seconds() as f32, 0.05, 1e-4));
    assert_eq!(clock.sample_frames(), frames_total as u64);

    // Starting mid-buffer consumes only the remaining frames; no sink is allowed.
    let offset = 1_200_usize;
    let clock2 = Arc::new(AudioClock::new(48_000, 2));
    let sunk2 = Arc::new(AtomicUsize::new(0));
    let sunk_for_sink = Arc::clone(&sunk2);
    let sink2 = Box::new(move |slice: &[f32], _rate: u32, ch: u16| {
        sunk_for_sink.fetch_add(slice.len() / usize::from(ch.max(1)), Ordering::SeqCst);
    });
    let mut handle2 = spawn_audio_playback(tone.clone(), Arc::clone(&clock2), offset, Some(sink2));
    let deadline = Instant::now() + Duration::from_secs(5);
    while clock2.samples_played() < (frames_total - offset) as u64 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    handle2.stop();
    assert_eq!(clock2.samples_played(), (frames_total - offset) as u64);
    assert_eq!(sunk2.load(Ordering::SeqCst), frames_total - offset);

    // Without a sink the clock still advances in real time; stopping early cancels promptly.
    let clock3 = Arc::new(AudioClock::new(48_000, 2));
    let long = generate_tone(220.0, 48_000, 0.5, 0.3);
    let mut handle3 = spawn_audio_playback(long, Arc::clone(&clock3), 0, None);
    std::thread::sleep(Duration::from_millis(40));
    let before_stop = clock3.samples_played();
    let stop_started = Instant::now();
    handle3.stop();
    assert!(
        stop_started.elapsed() < Duration::from_secs(1),
        "stop should join promptly"
    );
    assert!(before_stop > 0, "clock should have advanced before stop");
    assert!(
        clock3.samples_played() < 24_000,
        "0.5 s buffer must not finish within 40 ms"
    );
    let after_stop = clock3.samples_played();
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(
        clock3.samples_played(),
        after_stop,
        "stopped worker must not advance the clock"
    );
}

#[test]
fn export_preset_validation_and_persistence() -> Result<(), Box<dyn std::error::Error>> {
    let preset = ExportPreset::default();
    assert!(preset.validate().is_ok());
    let profile = preset.target_profile();
    assert_eq!(profile.container, ContainerFormat::Mov);
    assert_eq!(profile.codec, CodecFamily::ProRes);
    assert_eq!(profile.bit_depth, BitDepth::Bit10);
    assert_eq!(
        (profile.width, profile.height, profile.fps),
        (1920, 1080, 24)
    );

    let invalid_cases: Vec<(&str, ExportPreset)> = vec![
        (
            "empty name",
            ExportPreset {
                name: "  ".to_owned(),
                ..preset.clone()
            },
        ),
        (
            "zero width",
            ExportPreset {
                width: 0,
                ..preset.clone()
            },
        ),
        (
            "zero height",
            ExportPreset {
                height: 0,
                ..preset.clone()
            },
        ),
        (
            "odd width",
            ExportPreset {
                width: 1921,
                ..preset.clone()
            },
        ),
        (
            "odd height",
            ExportPreset {
                height: 1081,
                ..preset.clone()
            },
        ),
        (
            "too wide",
            ExportPreset {
                width: 16_386,
                ..preset.clone()
            },
        ),
        (
            "too tall",
            ExportPreset {
                height: 16_386,
                ..preset.clone()
            },
        ),
        (
            "huge frame",
            ExportPreset {
                width: 16_384,
                height: 16_384,
                ..preset.clone()
            },
        ),
        (
            "fps 0",
            ExportPreset {
                fps: 0,
                ..preset.clone()
            },
        ),
        (
            "fps 241",
            ExportPreset {
                fps: 241,
                ..preset.clone()
            },
        ),
        (
            "bitrate 0",
            ExportPreset {
                video_bitrate_kbps: 0,
                ..preset.clone()
            },
        ),
        (
            "bitrate too high",
            ExportPreset {
                video_bitrate_kbps: 2_000_001,
                ..preset.clone()
            },
        ),
        (
            "rate 0",
            ExportPreset {
                sample_rate: 0,
                ..preset.clone()
            },
        ),
        (
            "rate too high",
            ExportPreset {
                sample_rate: 384_001,
                ..preset.clone()
            },
        ),
        (
            "channels 0",
            ExportPreset {
                channels: 0,
                ..preset.clone()
            },
        ),
        (
            "channels 33",
            ExportPreset {
                channels: 33,
                ..preset.clone()
            },
        ),
        (
            "png with h264",
            ExportPreset {
                container: ContainerFormat::PngSequence,
                codec: CodecFamily::H264,
                ..preset.clone()
            },
        ),
    ];
    for (label, candidate) in invalid_cases {
        assert!(
            matches!(candidate.validate(), Err(ExportError::InvalidPreset(_))),
            "case '{label}' should be rejected"
        );
    }
    // Boundary values are accepted.
    assert!(
        ExportPreset {
            fps: 240,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(
        ExportPreset {
            fps: 1,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(
        ExportPreset {
            video_bitrate_kbps: 2_000_000,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(
        ExportPreset {
            video_bitrate_kbps: 1,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(
        ExportPreset {
            sample_rate: 384_000,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(
        ExportPreset {
            channels: 32,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(
        ExportPreset {
            width: 16_382,
            height: 2,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );
    assert!(png_preset("PNG", 640, 360, 24, false).validate().is_ok());
    assert!(
        ExportPreset {
            container: ContainerFormat::PngSequence,
            codec: CodecFamily::Unknown,
            ..preset.clone()
        }
        .validate()
        .is_ok()
    );

    // JSON persistence round-trip.
    let dir = temp_dir("preset")?;
    let path = dir.join("nested").join("master.json");
    let mut custom = png_preset("My Custom Preset", 1280, 720, 30, true);
    custom.color = Some(ColorInfo::default());
    custom.save_to_file(&path)?;
    let text = fs::read_to_string(&path)?;
    assert!(text.contains("\"name\": \"My Custom Preset\""));
    assert!(text.contains("\"prefer_smart_copy\": true"));
    let loaded = ExportPreset::load_from_file(&path)?;
    assert_eq!(loaded, custom);
    // Invalid presets are never persisted.
    let bad = ExportPreset {
        fps: 0,
        ..custom.clone()
    };
    assert!(matches!(
        bad.save_to_file(&dir.join("bad.json")),
        Err(ExportError::InvalidPreset(_))
    ));
    assert!(!dir.join("bad.json").exists());

    // Load failures: missing file, corrupt JSON, invalid values, oversized file.
    assert!(matches!(
        ExportPreset::load_from_file(&dir.join("missing.json")),
        Err(ExportError::Io(_))
    ));
    let corrupt = dir.join("corrupt.json");
    fs::write(&corrupt, "{ not valid json")?;
    assert!(matches!(
        ExportPreset::load_from_file(&corrupt),
        Err(ExportError::Json(_))
    ));
    let invalid_json = dir.join("invalid.json");
    let mut invalid_value = custom.clone();
    invalid_value.fps = 0;
    fs::write(&invalid_json, serde_json::to_string(&invalid_value)?)?;
    assert!(matches!(
        ExportPreset::load_from_file(&invalid_json),
        Err(ExportError::InvalidPreset(_))
    ));
    let huge = dir.join("huge.json");
    fs::write(&huge, vec![b' '; 1024 * 1024 + 16])?;
    assert!(matches!(
        ExportPreset::load_from_file(&huge),
        Err(ExportError::InvalidPreset(_))
    ));

    fs::remove_dir_all(&dir)?;
    Ok(())
}

fn make_asset(path: Option<PathBuf>) -> MediaAsset {
    MediaAsset {
        id: 11,
        name: "A001_C001.mov".to_owned(),
        duration_frames: 240,
        resolution: "1920x1080".to_owned(),
        codec: "ProRes 422 HQ 10-bit".to_owned(),
        fps: 24,
        path,
        width: 1920,
        height: 1080,
        fps_rational: Some(RationalFps { num: 24, den: 1 }),
        color: Some(ColorInfo::default()),
        has_audio: true,
        sample_rate_hz: 48_000,
        channels: 2,
        proxy_path: None,
    }
}

fn smart_preset() -> ExportPreset {
    ExportPreset {
        color: Some(ColorInfo::default()),
        prefer_smart_copy: true,
        ..ExportPreset::default()
    }
}

fn assert_rejected(asset: &MediaAsset, preset: &ExportPreset, graded: bool, needle: &str) {
    let report = smart_copy_check(asset, preset, graded);
    assert!(
        !report.allowed,
        "expected Smart Copy rejection mentioning '{needle}': {report:?}"
    );
    assert_ne!(
        report.policy,
        nle_core::RenderPolicy::SmartStreamCopy,
        "rejected copy must re-encode"
    );
    assert!(
        report
            .reasons
            .iter()
            .any(|r| r.to_lowercase().contains(&needle.to_lowercase())),
        "reasons {:?} should mention '{needle}'",
        report.reasons
    );
}

#[test]
fn smart_copy_is_strict_across_every_stream_property() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("smart_copy")?;
    let source = dir.join("A001_C001.mov");
    fs::write(&source, b"placeholder media bytes")?;
    let asset = make_asset(Some(source));
    let preset = smart_preset();
    assert!(preset.validate().is_ok());
    let profile = asset.stream_profile();
    assert_eq!(profile.container, ContainerFormat::Mov);
    assert_eq!(profile.codec, CodecFamily::ProRes);
    assert_eq!(profile.bit_depth, BitDepth::Bit10);
    assert!(asset.is_online());

    // Exact metadata match with no grading -> Smart Copy allowed.
    let ok = smart_copy_check(&asset, &preset, false);
    assert!(ok.allowed, "baseline should copy: {ok:?}");
    assert_eq!(ok.policy, nle_core::RenderPolicy::SmartStreamCopy);
    assert!(ok.reasons.is_empty());
    let profile_copy = smart_copy_check(&asset, &preset, false);
    assert_eq!(ok, profile_copy, "decision is deterministic");

    // Policy opt-out, grade/FX and offline media.
    assert_rejected(
        &asset,
        &ExportPreset {
            prefer_smart_copy: false,
            ..preset.clone()
        },
        false,
        "smart copy",
    );
    let graded = smart_copy_check(&asset, &preset, true);
    assert!(!graded.allowed);
    assert_ne!(graded.policy, nle_core::RenderPolicy::SmartStreamCopy);
    assert!(graded.reasons.iter().any(|r| r.contains("grade")));
    assert_rejected(&make_asset(None), &preset, false, "offline");
    assert_rejected(
        &make_asset(Some(dir.join("missing.mov"))),
        &preset,
        false,
        "offline",
    );

    // Container / codec / bit depth / resolution / fps mismatches.
    assert_rejected(
        &asset,
        &ExportPreset {
            container: ContainerFormat::Mp4,
            ..preset.clone()
        },
        false,
        "container mismatch",
    );
    assert_rejected(
        &asset,
        &ExportPreset {
            codec: CodecFamily::H264,
            ..preset.clone()
        },
        false,
        "codec mismatch",
    );
    assert_rejected(
        &asset,
        &ExportPreset {
            bit_depth: BitDepth::Bit8,
            ..preset.clone()
        },
        false,
        "bit depth mismatch",
    );
    assert_rejected(
        &asset,
        &ExportPreset {
            width: 1280,
            height: 720,
            ..preset.clone()
        },
        false,
        "resolution mismatch",
    );
    assert_rejected(
        &asset,
        &ExportPreset {
            fps: 25,
            ..preset.clone()
        },
        false,
        "fps mismatch",
    );

    // Color metadata must be present on both sides and equal.
    assert_rejected(
        &make_asset(Some(dir.join("A001_C001.mov"))).clone_without_color(),
        &preset,
        false,
        "no probed color",
    );
    assert_rejected(
        &asset,
        &ExportPreset {
            color: None,
            ..preset.clone()
        },
        false,
        "does not declare color",
    );
    assert_rejected(
        &asset,
        &ExportPreset {
            color: Some(ColorInfo {
                primaries: ColorPrimaries::Bt2020,
                ..ColorInfo::default()
            }),
            ..preset.clone()
        },
        false,
        "color metadata mismatch",
    );
    // Audio mismatch only applies when the asset carries audio.
    assert_rejected(
        &asset,
        &ExportPreset {
            sample_rate: 44_100,
            ..preset.clone()
        },
        false,
        "audio mismatch",
    );
    assert_rejected(
        &asset,
        &ExportPreset {
            channels: 1,
            ..preset.clone()
        },
        false,
        "audio mismatch",
    );
    let mut silent_asset = asset.clone();
    silent_asset.has_audio = false;
    let no_audio = smart_copy_check(
        &silent_asset,
        &ExportPreset {
            sample_rate: 44_100,
            channels: 1,
            ..preset.clone()
        },
        false,
    );
    assert!(
        no_audio.allowed,
        "video-only source ignores audio preset fields: {no_audio:?}"
    );

    // Both sides lacking color metadata is acceptable when everything else matches.
    let mut no_color_asset = asset.clone();
    no_color_asset.color = None;
    let no_color = smart_copy_check(
        &no_color_asset,
        &ExportPreset {
            color: None,
            ..preset.clone()
        },
        false,
    );
    assert!(
        no_color.allowed,
        "matching absence of color tags should copy: {no_color:?}"
    );

    // Multiple mismatches report every cause, not just the first.
    let multi = smart_copy_check(
        &asset,
        &ExportPreset {
            container: ContainerFormat::Mkv,
            codec: CodecFamily::H264,
            bit_depth: BitDepth::Bit8,
            width: 1280,
            fps: 30,
            sample_rate: 44_100,
            ..preset.clone()
        },
        true,
    );
    assert!(!multi.allowed);
    assert!(
        multi.reasons.len() >= 7,
        "expected all mismatches listed: {:?}",
        multi.reasons
    );

    fs::remove_dir_all(&dir)?;
    Ok(())
}

trait CloneWithoutColor {
    fn clone_without_color(&self) -> MediaAsset;
}

impl CloneWithoutColor for MediaAsset {
    fn clone_without_color(&self) -> MediaAsset {
        let mut copy = self.clone();
        copy.color = None;
        copy
    }
}

struct ConstantSource {
    color: [u8; 4],
    width: u32,
    height: u32,
}

impl RenderSource for ConstantSource {
    fn frame_at(
        &mut self,
        _asset_id: u64,
        _source_frame: i64,
        width: u32,
        height: u32,
    ) -> Option<nle_core::RgbaImage> {
        if width != self.width || height != self.height {
            return None;
        }
        Some(nle_core::RgbaImage::new(width, height, self.color))
    }
}

#[test]
fn export_job_validation_and_timeline_frame_rendering() -> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("export_validate")?;
    let engine = EditorEngine::new_demo()?;
    let snapshot = engine.snapshot();
    let project = sample_view(&snapshot.project);
    let base = png_job(&project, &dir.join("out"), 0, 2);
    assert!(base.validate().is_ok());

    // Invalid ranges and invalid embedded presets are rejected.
    assert!(matches!(
        ExportJob {
            start_frame: -1,
            ..base.clone()
        }
        .validate(),
        Err(ExportError::InvalidRange(_))
    ));
    assert!(matches!(
        ExportJob {
            end_frame: -1,
            start_frame: -1,
            ..base.clone()
        }
        .validate(),
        Err(ExportError::InvalidRange(_))
    ));
    assert!(matches!(
        ExportJob {
            start_frame: 5,
            end_frame: 4,
            ..base.clone()
        }
        .validate(),
        Err(ExportError::InvalidRange(_))
    ));
    assert!(matches!(
        ExportJob {
            start_frame: 0,
            end_frame: nle_core::export::MAX_EXPORT_FRAMES,
            ..base.clone()
        }
        .validate(),
        Err(ExportError::InvalidRange(_))
    ));
    assert!(matches!(
        ExportJob {
            preset: ExportPreset {
                fps: 0,
                ..base.preset.clone()
            },
            ..base.clone()
        }
        .validate(),
        Err(ExportError::InvalidPreset(_))
    ));
    // Single-frame range is valid.
    assert!(
        ExportJob {
            start_frame: 4,
            end_frame: 4,
            ..base.clone()
        }
        .validate()
        .is_ok()
    );

    // Real frame rendering through the synthetic source.
    let pipeline = nle_core::ColorPipeline::default();
    let mut source = SyntheticRenderSource;
    let frame_a = render_timeline_frame(&mut source, &project, 10, 96, 54, &pipeline);
    let frame_b = render_timeline_frame(&mut source, &project, 10, 96, 54, &pipeline);
    let frame_c = render_timeline_frame(&mut source, &project, 11, 96, 54, &pipeline);
    assert_eq!((frame_a.width, frame_a.height), (96, 54));
    assert_eq!(frame_a.data.len(), 96 * 54 * 4);
    assert!(frame_a.data.chunks_exact(4).all(|px| px[3] == 255));
    assert_eq!(frame_a, frame_b, "rendering must be deterministic");
    assert_ne!(
        frame_a.data, frame_c.data,
        "moving marker band should change between frames"
    );
    // Different canvas size works too.
    let small = render_timeline_frame(&mut source, &project, 0, 16, 16, &pipeline);
    assert_eq!((small.width, small.height), (16, 16));
    assert_eq!(small.data.len(), 16 * 16 * 4);

    // Compositing honors clip windows, source overrides, track mute and per-clip grade.
    let clip = Clip {
        id: 77,
        asset_id: Some(5),
        linked_clip_id: None,
        title_text: None,
        name: "Solid".to_owned(),
        track_id: 1,
        start_frame: 10,
        duration_frames: 10,
        source_in_frame: 0,
        color_hex: "#ffffff".to_owned(),
        grade: ColorGrade::default(),
        transform: nle_core::model::ClipTransform::default(),
        keyframes: Vec::new(),
        selected_lut: None,
        transition_spec: None,
        node_graph: None,
    };
    let make_project = |muted: bool| Project {
        schema_version: nle_core::model::PROJECT_SCHEMA_VERSION,
        name: "Render Test".to_owned(),
        media_pool: Vec::new(),
        timeline: Timeline {
            name: "T".to_owned(),
            fps: 24,
            playhead_frame: 0,
            mark_in: None,
            mark_out: None,
            tracks: vec![Track {
                id: 1,
                name: "V1".to_owned(),
                kind: TrackKind::Video,
                muted,
                solo: false,
                locked: false,
                clips: vec![clip.clone()],
            }],
            markers: Vec::new(),
            transitions: Vec::new(),
        },
        lut_path: None,
        selected_lut: None,
        extra_timelines: Vec::new(),
        active_timeline_idx: 0,
        active_version_id: "main".to_owned(),
        active_version_label: "Main".to_owned(),
        owner_label: None,
        host_id: "Host".to_owned(),
    };
    let project_on = make_project(false);
    let mut solid = ConstantSource {
        color: [10, 20, 30, 255],
        width: 16,
        height: 9,
    };
    let inside = render_timeline_frame(&mut solid, &project_on, 15, 16, 9, &pipeline);
    assert_eq!(inside.data, [10, 20, 30, 255].repeat(16 * 9));
    // Outside the clip window there is no media -> deterministic generated pattern (not the solid).
    let outside = render_timeline_frame(&mut solid, &project_on, 25, 16, 9, &pipeline);
    assert_ne!(outside.data, inside.data);
    assert!(outside.data.chunks_exact(4).all(|px| px[3] == 255));
    // Muted video track is skipped, so even inside the clip window the canvas falls back to the
    // frame-indexed generated pattern (identical to the no-media render at the same frame).
    let project_muted = make_project(true);
    let muted_15 = render_timeline_frame(&mut solid, &project_muted, 15, 16, 9, &pipeline);
    let muted_25 = render_timeline_frame(&mut solid, &project_muted, 25, 16, 9, &pipeline);
    assert_ne!(muted_15.data, inside.data);
    assert_eq!(muted_25.data, outside.data);
    // A source that declines the request falls back to the generated pattern for that clip's
    // asset id and clip-relative source frame (clip starts at 10, so timeline frame 15 -> source 5).
    let mut declining = ConstantSource {
        color: [1, 2, 3, 255],
        width: 32,
        height: 32,
    };
    let fallback = render_timeline_frame(&mut declining, &project_on, 15, 16, 9, &pipeline);
    let expected_fallback = nle_core::export::generated_pattern(5, 5, 16, 9);
    assert_eq!(fallback.data, expected_fallback.data);
    assert_eq!(
        outside.data,
        nle_core::export::generated_pattern(0, 25, 16, 9).data
    );
    assert_eq!(
        muted_15.data,
        nle_core::export::generated_pattern(0, 15, 16, 9).data
    );
    // A global non-identity pipeline (gain 0.5) darkens the rendered canvas.
    let darker_pipeline = nle_core::ColorPipeline {
        working_space: nle_core::WorkingSpace::LinearRec709,
        grade: ColorGrade {
            gain: 0.5,
            ..ColorGrade::default()
        },
        lut: None,
    };
    let darker = render_timeline_frame(&mut solid, &project_on, 15, 16, 9, &darker_pipeline);
    assert!(darker.pixel(0, 0)[0] < inside.pixel(0, 0)[0]);
    assert_eq!(darker.pixel(0, 0)[3], 255);

    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn render_queue_runs_png_sequence_reports_progress_and_handles_failure_and_cancel()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("render_queue")?;
    let engine = EditorEngine::new_demo()?;
    let project = sample_view(&engine.snapshot().project);

    // Empty queue introspection and validation errors.
    let queue = RenderQueue::new(2);
    assert!(queue.all_jobs().is_empty());
    assert!(queue.job_status(1).is_none());
    assert!(queue.wait_idle(Duration::from_millis(50)));
    assert!(!queue.cancel(42));
    assert!(matches!(
        queue.submit(ExportJob {
            start_frame: 3,
            end_frame: 1,
            ..png_job(&project, &dir.join("bad"), 3, 1)
        }),
        Err(ExportError::InvalidRange(_))
    ));
    assert!(matches!(
        queue.submit(ExportJob {
            preset: ExportPreset {
                fps: 0,
                ..png_preset("bad", 16, 16, 0, false)
            },
            ..png_job(&project, &dir.join("bad2"), 0, 0)
        }),
        Err(ExportError::InvalidPreset(_))
    ));
    assert!(
        queue.all_jobs().is_empty(),
        "rejected jobs must not be recorded"
    );

    // Successful 3-frame PNG sequence.
    let out_dir = dir.join("png_out");
    let done_id = queue.submit(png_job(&project, &out_dir, 0, 2))?;
    assert_eq!(done_id, 1);
    let status = queue
        .wait_for(done_id, Duration::from_secs(20))
        .expect("job status exists");
    assert_eq!(status.state, JobState::Done, "status: {status:?}");
    assert_eq!(status.frames_done, 3);
    assert_eq!(status.total_frames, 3);
    assert!(approx(status.progress, 1.0, 1e-6));
    assert_eq!(status.output.as_deref(), Some(out_dir.as_path()));
    assert!(status.error.is_none());
    assert_eq!(status.label, "PNG 3 frames");
    assert!(queue.wait_idle(Duration::from_secs(5)));
    assert!(!queue.cancel(done_id), "finished jobs cannot be cancelled");
    // All three PNG frames exist and decode to the requested dimensions.
    for idx in 0..3 {
        let png_path = out_dir.join(format!("frame_{idx:06}.png"));
        assert!(png_path.is_file(), "missing {}", png_path.display());
        assert!(fs::metadata(&png_path)?.len() > 0);
        let decoded = load_image_file(&png_path)?;
        assert_eq!((decoded.width, decoded.height), (32, 18));
        assert_eq!(decoded.data.len(), 32 * 18 * 4);
    }
    assert!(!out_dir.join("frame_000003.png").exists());
    assert_eq!(queue.all_jobs().len(), 1);

    // Failure: a PNG output path that is an existing file cannot become a directory.
    let blocker = dir.join("not_a_directory");
    fs::write(&blocker, b"file")?;
    let fail_id = queue.submit(png_job(&project, &blocker, 0, 0))?;
    let failed = queue
        .wait_for(fail_id, Duration::from_secs(10))
        .expect("failed job status");
    assert_eq!(failed.state, JobState::Failed, "status: {failed:?}");
    assert!(failed.error.as_deref().is_some_and(|e| !e.is_empty()));
    assert!(failed.output.is_none());
    assert_eq!(failed.progress, 0.0);
    assert!(queue.wait_idle(Duration::from_secs(5)));

    // Failure independent of ffmpeg availability: a non-PNG container with an impossible output path.
    let ffmpeg_job = ExportJob {
        label: "FFmpeg container job".to_owned(),
        project: project.clone(),
        preset: ExportPreset::default(),
        output: blocker.join("nested").join("out.mov"),
        start_frame: 0,
        end_frame: 0,
        source_mode: ExportSourceMode::Synthetic,
    };
    let ffmpeg_id = queue.submit(ffmpeg_job)?;
    let ffmpeg_status = queue
        .wait_for(ffmpeg_id, Duration::from_secs(15))
        .expect("ffmpeg job status");
    assert_eq!(
        ffmpeg_status.state,
        JobState::Failed,
        "status: {ffmpeg_status:?}"
    );
    let err = ffmpeg_status.error.unwrap_or_default();
    let lower = err.to_lowercase();
    assert!(
        lower.contains("ffmpeg") || lower.contains("directory") || lower.contains("i/o"),
        "unexpected failure message: {err}"
    );

    // Cancellation with a single worker: one long job is cancelled while running, and a queued
    // job behind it is cancelled before it ever starts.
    let slow = RenderQueue::new(1);
    let big_preset = png_preset("Slow PNG", 640, 360, 24, false);
    let slow_job = ExportJob {
        label: "Slow".to_owned(),
        project: project.clone(),
        preset: big_preset,
        output: dir.join("slow_out"),
        start_frame: 0,
        end_frame: 47,
        source_mode: ExportSourceMode::Synthetic,
    };
    let running_id = slow.submit(slow_job)?;
    let wait_running = Instant::now() + Duration::from_secs(5);
    let mut observed_running = false;
    while Instant::now() < wait_running {
        if let Some(st) = slow.job_status(running_id) {
            if st.state == JobState::Running {
                observed_running = true;
                break;
            }
            if matches!(
                st.state,
                JobState::Done | JobState::Failed | JobState::Cancelled
            ) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        observed_running,
        "long job should reach Running before cancellation"
    );
    let queued_id = slow.submit(png_job(&project, &dir.join("queued_out"), 0, 1))?;
    // With the single worker busy, the second job is still queued and cancels immediately.
    assert!(slow.cancel(queued_id), "queued job must be cancellable");
    let queued_status = slow.job_status(queued_id).expect("queued status");
    assert_eq!(queued_status.state, JobState::Cancelled);
    assert_eq!(
        queued_status.error.as_deref(),
        Some("cancelled before start")
    );
    assert!(
        !slow.cancel(queued_id),
        "already cancelled job reports false"
    );
    assert!(slow.cancel(running_id), "running job must be cancellable");
    let running_status = slow
        .wait_for(running_id, Duration::from_secs(20))
        .expect("running status");
    assert!(
        matches!(running_status.state, JobState::Cancelled | JobState::Done),
        "status: {running_status:?}"
    );
    assert!(
        running_status.frames_done < running_status.total_frames,
        "long job should stop early"
    );
    if running_status.state == JobState::Cancelled {
        assert_eq!(running_status.error.as_deref(), Some("cancelled"));
    }
    assert!(slow.wait_idle(Duration::from_secs(5)));
    // The queued job never produced output.
    assert!(!dir.join("queued_out").join("frame_000000.png").exists());

    // Engine integration: queue_export validates, runs on the engine queue and updates jobs.
    let mut engine = EditorEngine::new_demo()?;
    let engine_project = sample_view(&engine.snapshot().project);
    let engine_out = dir.join("engine_out");
    let queued = engine.queue_export(png_job(&engine_project, &engine_out, 0, 1))?;
    let status = engine
        .render_queue()
        .wait_for(queued, Duration::from_secs(20))
        .expect("engine job status");
    assert_eq!(status.state, JobState::Done, "status: {status:?}");
    assert!(engine_out.join("frame_000001.png").is_file());
    assert!(matches!(
        engine.queue_export(ExportJob {
            start_frame: 2,
            end_frame: 0,
            ..png_job(&engine_project, &dir.join("bad3"), 2, 0)
        }),
        Err(ExportError::InvalidRange(_))
    ));
    assert!(engine.render_queue().all_jobs().len() == 1);

    drop(slow);
    drop(queue);
    fs::remove_dir_all(&dir)?;
    Ok(())
}
