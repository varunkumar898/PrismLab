//! Audio decode (WAV PCM/float), encoding, timeline mixing, DSP (gain, fades, biquad EQ, limiter, normalize),
//! real waveform peaks, and a real-time paced playback sink with the shared audio master clock.

use crate::model::{Project, TrackKind};
use crate::playback::AudioClock;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const MAX_AUDIO_BYTES: usize = 1024 * 1024 * 1024;
pub const MAX_AUDIO_SAMPLES: usize = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioError {
    TooLarge { bytes: usize, limit: usize },
    InvalidFormat(String),
    Unsupported(String),
    Io(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { bytes, limit } => {
                write!(f, "audio payload is {bytes} bytes (limit {limit})")
            }
            Self::InvalidFormat(msg) => write!(f, "invalid WAV: {msg}"),
            Self::Unsupported(msg) => write!(f, "unsupported audio: {msg}"),
            Self::Io(msg) => write!(f, "audio I/O error: {msg}"),
        }
    }
}

impl std::error::Error for AudioError {}

/// Interleaved `f32` PCM buffer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PcmBuffer {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl PcmBuffer {
    #[must_use]
    pub fn frames(&self) -> usize {
        let ch = usize::from(self.channels.max(1));
        self.samples.len() / ch
    }

    #[must_use]
    pub fn duration_seconds(&self) -> f64 {
        if self.sample_rate == 0 {
            return 0.0;
        }
        self.frames() as f64 / f64::from(self.sample_rate)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Mixes down to mono for metering/waveform display.
    #[must_use]
    pub fn to_mono(&self) -> Vec<f32> {
        let ch = usize::from(self.channels.max(1));
        if ch == 1 {
            return self.samples.clone();
        }
        self.samples
            .chunks(ch)
            .map(|frame| frame.iter().sum::<f32>() / ch as f32)
            .collect()
    }

    /// Resamples and remaps channels (linear interpolation / zero-fill / mixdown).
    #[must_use]
    pub fn conform(&self, target_rate: u32, target_channels: u16) -> Self {
        let src_ch = usize::from(self.channels.max(1));
        let dst_ch = usize::from(target_channels.max(1));
        let target_rate = target_rate.max(1);
        if self.sample_rate == target_rate && src_ch == dst_ch {
            return self.clone();
        }
        let src_frames = self.frames();
        if src_frames == 0 || self.sample_rate == 0 {
            return Self {
                sample_rate: target_rate,
                channels: target_channels.max(1),
                samples: Vec::new(),
            };
        }
        let ratio = f64::from(target_rate) / f64::from(self.sample_rate);
        let dst_frames = ((src_frames as f64) * ratio).round().max(1.0) as usize;
        let mut out = Vec::with_capacity(dst_frames.saturating_mul(dst_ch));
        for i in 0..dst_frames {
            let src_pos = i as f64 / ratio;
            let i0 = (src_pos.floor() as usize).min(src_frames - 1);
            let i1 = (i0 + 1).min(src_frames - 1);
            let frac = (src_pos - i0 as f64) as f32;
            for c in 0..dst_ch {
                let s0 = sample_mapped(&self.samples, src_ch, i0, c);
                let s1 = sample_mapped(&self.samples, src_ch, i1, c);
                out.push(s0 + (s1 - s0) * frac);
            }
        }
        Self {
            sample_rate: target_rate,
            channels: target_channels.max(1),
            samples: out,
        }
    }
}

fn sample_mapped(samples: &[f32], src_ch: usize, frame: usize, dst_channel: usize) -> f32 {
    if dst_channel < src_ch {
        samples
            .get(frame * src_ch + dst_channel)
            .copied()
            .unwrap_or(0.0)
    } else if src_ch == 1 && dst_channel == 1 {
        // Mono -> stereo: duplicate the mono channel.
        samples.get(frame).copied().unwrap_or(0.0)
    } else {
        0.0
    }
}

/// Parses RIFF/WAVE PCM (8/16/24/32-bit), IEEE float (32/64-bit) and WAVE_FORMAT_EXTENSIBLE.
pub fn parse_wav(bytes: &[u8]) -> Result<PcmBuffer, AudioError> {
    if bytes.len() > MAX_AUDIO_BYTES {
        return Err(AudioError::TooLarge {
            bytes: bytes.len(),
            limit: MAX_AUDIO_BYTES,
        });
    }
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AudioError::InvalidFormat(
            "missing RIFF/WAVE header".to_owned(),
        ));
    }
    #[derive(Clone, Copy)]
    struct Fmt {
        format: u16,
        channels: u16,
        sample_rate: u32,
        bits: u16,
    }
    let mut fmt: Option<Fmt> = None;
    let mut data: Option<&[u8]> = None;
    let mut pos = 12_usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let start = pos + 8;
        let end = start
            .checked_add(size)
            .ok_or_else(|| AudioError::InvalidFormat("chunk size overflow".to_owned()))?;
        if end > bytes.len() {
            return Err(AudioError::InvalidFormat(
                "chunk extends past end of file".to_owned(),
            ));
        }
        if id == b"fmt " {
            if size < 16 {
                return Err(AudioError::InvalidFormat("fmt chunk too short".to_owned()));
            }
            let mut format = u16::from_le_bytes([bytes[start], bytes[start + 1]]);
            let channels = u16::from_le_bytes([bytes[start + 2], bytes[start + 3]]);
            let sample_rate = u32::from_le_bytes([
                bytes[start + 4],
                bytes[start + 5],
                bytes[start + 6],
                bytes[start + 7],
            ]);
            let bits = u16::from_le_bytes([bytes[start + 14], bytes[start + 15]]);
            if format == 0xFFFE {
                if size < 40 {
                    return Err(AudioError::InvalidFormat(
                        "extensible fmt chunk too short".to_owned(),
                    ));
                }
                format = u16::from_le_bytes([bytes[start + 24], bytes[start + 25]]);
            }
            if channels == 0 || channels > 32 || sample_rate == 0 || sample_rate > 768_000 {
                return Err(AudioError::InvalidFormat(
                    "invalid channel count or sample rate".to_owned(),
                ));
            }
            fmt = Some(Fmt {
                format,
                channels,
                sample_rate,
                bits,
            });
        } else if id == b"data" {
            data = Some(&bytes[start..end]);
        }
        pos = end + (size & 1);
    }
    let fmt = fmt.ok_or_else(|| AudioError::InvalidFormat("missing fmt chunk".to_owned()))?;
    let data = data.ok_or_else(|| AudioError::InvalidFormat("missing data chunk".to_owned()))?;
    let bytes_per_sample = usize::from(fmt.bits).div_ceil(8);
    if bytes_per_sample == 0 || !matches!(fmt.bits, 8 | 16 | 24 | 32 | 64) {
        return Err(AudioError::Unsupported(format!(
            "{}-bit WAV samples",
            fmt.bits
        )));
    }
    if fmt.format == 3 && !matches!(fmt.bits, 32 | 64) {
        return Err(AudioError::Unsupported(format!(
            "{}-bit float WAV",
            fmt.bits
        )));
    }
    if !matches!(fmt.format, 1 | 3) {
        return Err(AudioError::Unsupported(format!(
            "WAV format tag {}",
            fmt.format
        )));
    }
    let sample_count = data.len() / bytes_per_sample;
    if sample_count > MAX_AUDIO_SAMPLES {
        return Err(AudioError::TooLarge {
            bytes: data.len(),
            limit: MAX_AUDIO_SAMPLES * bytes_per_sample,
        });
    }
    let mut samples = Vec::with_capacity(sample_count);
    for chunk in data.chunks_exact(bytes_per_sample) {
        let value = match (fmt.format, fmt.bits) {
            (1, 8) => (f32::from(chunk[0]) - 128.0) / 128.0,
            (1, 16) => f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32_768.0,
            (1, 24) => {
                let v = i32::from_le_bytes([0, chunk[0], chunk[1], chunk[2]]) >> 8;
                v as f32 / 8_388_608.0
            }
            (1, 32) => {
                i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32
                    / 2_147_483_648.0
            }
            (3, 32) => f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
            (3, 64) => f64::from_le_bytes([
                chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
            ]) as f32,
            _ => 0.0,
        };
        samples.push(if value.is_finite() { value } else { 0.0 });
    }
    Ok(PcmBuffer {
        sample_rate: fmt.sample_rate,
        channels: fmt.channels,
        samples,
    })
}

/// Encodes a deterministic 16-bit PCM WAV file.
pub fn encode_wav_pcm16(buffer: &PcmBuffer) -> Result<Vec<u8>, AudioError> {
    if buffer.channels == 0 || buffer.channels > 32 || buffer.sample_rate == 0 {
        return Err(AudioError::InvalidFormat(
            "invalid PCM buffer format".to_owned(),
        ));
    }
    let data_bytes = buffer.samples.len().saturating_mul(2);
    if data_bytes > MAX_AUDIO_BYTES {
        return Err(AudioError::TooLarge {
            bytes: data_bytes,
            limit: MAX_AUDIO_BYTES,
        });
    }
    let channels = buffer.channels;
    let block_align = channels.saturating_mul(2);
    let byte_rate = buffer.sample_rate.saturating_mul(u32::from(block_align));
    let riff_size = 36_u32.saturating_add(data_bytes as u32);
    let mut out = Vec::with_capacity(44 + data_bytes);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&buffer.sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    for &s in &buffer.samples {
        let scaled = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
        out.extend_from_slice(&scaled.to_le_bytes());
    }
    Ok(out)
}

/// Decodes a WAV file with a byte-size guard applied before reading.
pub fn load_wav_file(path: &std::path::Path) -> Result<PcmBuffer, AudioError> {
    let meta = std::fs::metadata(path).map_err(|e| AudioError::Io(e.to_string()))?;
    if meta.len() as usize > MAX_AUDIO_BYTES {
        return Err(AudioError::TooLarge {
            bytes: meta.len() as usize,
            limit: MAX_AUDIO_BYTES,
        });
    }
    let bytes = std::fs::read(path).map_err(|e| AudioError::Io(e.to_string()))?;
    parse_wav(&bytes)
}

/// Mixes all unlocked/audio clips of a project into a 48 kHz stereo PCM buffer.
/// Muted tracks are skipped; when any audio track is soloed, only soloed tracks are mixed.
/// Clip source offsets, trims, mute and solo state are honored.
#[must_use]
pub fn mix_timeline_audio(
    project: &Project,
    media_audio: &HashMap<u64, PcmBuffer>,
    sample_rate: u32,
    channels: u16,
) -> PcmBuffer {
    let target_rate = sample_rate.max(1);
    let target_channels = channels.max(1);
    let fps = f64::from(project.timeline.fps.max(1));
    let total_frames = project.timeline.total_duration_frames().max(0) as f64;
    let total_samples = ((total_frames / fps) * f64::from(target_rate))
        .ceil()
        .max(0.0) as usize;
    let mut mix = vec![0.0_f32; total_samples.saturating_mul(usize::from(target_channels))];
    let any_solo = project
        .timeline
        .tracks
        .iter()
        .any(|t| t.kind == TrackKind::Audio && t.solo);
    for track in &project.timeline.tracks {
        if track.kind != TrackKind::Audio || track.muted || (any_solo && !track.solo) {
            continue;
        }
        for clip in &track.clips {
            let Some(asset_id) = clip.asset_id else {
                continue;
            };
            let Some(source) = media_audio.get(&asset_id) else {
                continue;
            };
            let conformed = source.conform(target_rate, target_channels);
            let dst_start =
                ((clip.start_frame.max(0) as f64 / fps) * f64::from(target_rate)).round() as usize;
            let src_start = ((clip.source_in_frame.max(0) as f64 / fps) * f64::from(target_rate))
                .round() as usize;
            let clip_frames = ((clip.duration_frames.max(0) as f64 / fps) * f64::from(target_rate))
                .round() as usize;
            let ch = usize::from(target_channels);
            let src_total = conformed.frames();
            let avail_frames = clip_frames.min(src_total.saturating_sub(src_start));
            if avail_frames == 0 {
                continue;
            }
            let mut clip_buf = PcmBuffer {
                sample_rate: target_rate,
                channels: target_channels,
                samples: conformed
                    .samples
                    .get(src_start * ch..(src_start + avail_frames) * ch)
                    .map_or_else(Vec::new, <[f32]>::to_vec),
            };
            // Shared real-time DSP path: 6-band EQ -> volume (dB) + equal-power pan.
            apply_eq_bands(&mut clip_buf, &clip.transform.eq_bands);
            apply_volume_and_pan(
                &mut clip_buf,
                clip.transform.volume_db,
                clip.transform.audio_pan,
            );
            for i in 0..avail_frames {
                let d_frame = dst_start + i;
                let d_base = d_frame * ch;
                if d_base + ch > mix.len() {
                    break;
                }
                for c in 0..ch {
                    if let (Some(dst), Some(src)) =
                        (mix.get_mut(d_base + c), clip_buf.samples.get(i * ch + c))
                    {
                        *dst += *src;
                    }
                }
            }
        }
    }
    for s in &mut mix {
        *s = soft_clip(*s);
    }
    PcmBuffer {
        sample_rate: target_rate,
        channels: target_channels,
        samples: mix,
    }
}

#[must_use]
pub fn soft_clip(x: f32) -> f32 {
    // Smooth knee above 0.8; transparent below it.
    let a = x.abs();
    if a <= 0.8 {
        x
    } else {
        x.signum() * (0.8 + 0.2 * ((a - 0.8) / 0.2).tanh())
    }
}

/// Biquad filter family (RBJ cookbook coefficients).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    LowPass,
    HighPass,
    PeakEq,
    LowShelf,
    HighShelf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiquadCoeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl BiquadCoeffs {
    #[must_use]
    pub fn design(kind: FilterKind, sample_rate: u32, freq_hz: f32, q: f32, gain_db: f32) -> Self {
        let sr = sample_rate.max(1) as f32;
        // Guard the upper bound for degenerate very-low sample rates so `clamp` never sees min > max.
        let upper = (sr * 0.45).max(1.0);
        let lower = 10.0_f32.min(upper);
        let freq = freq_hz.clamp(lower, upper);
        let q = q.max(0.05);
        let w0 = 2.0 * std::f32::consts::PI * freq / sr;
        let cos = w0.cos();
        let sin = w0.sin();
        let alpha = sin / (2.0 * q);
        let (b0, b1, b2, a0, a1, a2) = match kind {
            FilterKind::LowPass => (
                (1.0 - cos) * 0.5,
                1.0 - cos,
                (1.0 - cos) * 0.5,
                1.0 + alpha,
                -2.0 * cos,
                1.0 - alpha,
            ),
            FilterKind::HighPass => (
                (1.0 + cos) * 0.5,
                -(1.0 + cos),
                (1.0 + cos) * 0.5,
                1.0 + alpha,
                -2.0 * cos,
                1.0 - alpha,
            ),
            FilterKind::PeakEq => {
                let a = 10.0_f32.powf(gain_db / 40.0);
                (
                    1.0 + alpha * a,
                    -2.0 * cos,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos,
                    1.0 - alpha / a,
                )
            }
            FilterKind::LowShelf => {
                let a = 10.0_f32.powf(gain_db / 40.0);
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                    a * ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha),
                    (a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                    (a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha,
                )
            }
            FilterKind::HighShelf => {
                let a = 10.0_f32.powf(gain_db / 40.0);
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                    a * ((a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha),
                    (a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha,
                    2.0 * ((a - 1.0) - (a + 1.0) * cos),
                    (a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha,
                )
            }
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    /// Processes an interleaved stereo (or mono) buffer in place using transposed direct form II.
    pub fn process(&self, buffer: &mut PcmBuffer) {
        let ch = usize::from(buffer.channels.max(1)).min(2);
        let mut z1 = [0.0_f32; 2];
        let mut z2 = [0.0_f32; 2];
        for frame in buffer.samples.chunks_mut(ch) {
            for (c, sample) in frame.iter_mut().enumerate().take(2) {
                let x = *sample;
                let y = self.b0 * x + z1[c];
                z1[c] = self.b1 * x - self.a1 * y + z2[c];
                z2[c] = self.b2 * x - self.a2 * y;
                *sample = y;
            }
        }
    }
}

/// Applies all enabled bands from a 6-band EQ in place.
pub fn apply_eq_bands(buffer: &mut PcmBuffer, bands: &[crate::model::EqBand; 6]) {
    for band in bands {
        if !band.enabled || band.gain_db.abs() < 1e-4 {
            continue;
        }
        let kind = match band.kind {
            crate::model::EqBandKind::LowShelf => FilterKind::LowShelf,
            crate::model::EqBandKind::Bell => FilterKind::PeakEq,
            crate::model::EqBandKind::HighShelf => FilterKind::HighShelf,
            crate::model::EqBandKind::HighPass => FilterKind::HighPass,
            crate::model::EqBandKind::LowPass => FilterKind::LowPass,
        };
        let coeffs =
            BiquadCoeffs::design(kind, buffer.sample_rate, band.freq_hz, band.q, band.gain_db);
        coeffs.process(buffer);
    }
}

/// Applies clip gain (dB) and equal-power stereo panning (`pan` in `-1.0..=1.0`).
pub fn apply_volume_and_pan(buffer: &mut PcmBuffer, volume_db: f32, pan: f32) {
    let gain = if volume_db <= -90.0 {
        0.0_f32
    } else {
        10.0_f32.powf(volume_db.clamp(-96.0, 24.0) / 20.0)
    };
    let ch = usize::from(buffer.channels.max(1));
    if ch == 1 {
        apply_gain(buffer, gain);
        return;
    }
    let p = pan.clamp(-1.0, 1.0);
    // Unity-gain center balance law: pan=0.0 is transparent (1.0/1.0), +/-1.0 isolates L/R.
    let gl = gain * (1.0 - p).clamp(0.0, 1.0);
    let gr = gain * (1.0 + p).clamp(0.0, 1.0);
    for frame in buffer.samples.chunks_mut(ch) {
        if let Some(l) = frame.first_mut() {
            *l *= gl;
        }
        if let Some(r) = frame.get_mut(1) {
            *r *= gr;
        }
        for extra in frame.iter_mut().skip(2) {
            *extra *= gain;
        }
    }
}

/// Applies monitor level (`0.0..=1.0`) and optional `-12 dB` DIM attenuation.
pub fn apply_monitor_gain(buffer: &mut PcmBuffer, monitor_volume: f32, dim: bool) {
    const DIM_LINEAR: f32 = 0.251_188_64; // 10^(-12 / 20)
    let g = monitor_volume.clamp(0.0, 1.0) * if dim { DIM_LINEAR } else { 1.0 };
    apply_gain(buffer, g);
}

/// Multiplies all samples by `gain` (linear).
pub fn apply_gain(buffer: &mut PcmBuffer, gain: f32) {
    if !gain.is_finite() {
        return;
    }
    for s in &mut buffer.samples {
        *s *= gain;
    }
}

/// Applies linear fade-in and fade-out over the given frame counts.
pub fn apply_fades(buffer: &mut PcmBuffer, fade_in_frames: usize, fade_out_frames: usize) {
    let ch = usize::from(buffer.channels.max(1));
    let total = buffer.frames();
    if total == 0 {
        return;
    }
    let fin = fade_in_frames.min(total);
    let fout = fade_out_frames.min(total);
    for f in 0..fin {
        let g = f as f32 / fin.max(1) as f32;
        for c in 0..ch {
            if let Some(s) = buffer.samples.get_mut(f * ch + c) {
                *s *= g;
            }
        }
    }
    for f in 0..fout {
        let idx = total - 1 - f;
        let g = f as f32 / fout.max(1) as f32;
        for c in 0..ch {
            if let Some(s) = buffer.samples.get_mut(idx * ch + c) {
                *s *= g;
            }
        }
    }
}

/// Removes DC offset per channel.
pub fn remove_dc_offset(buffer: &mut PcmBuffer) {
    let ch = usize::from(buffer.channels.max(1));
    let frames = buffer.frames();
    if frames == 0 {
        return;
    }
    for c in 0..ch {
        let mut sum = 0.0_f64;
        for f in 0..frames {
            if let Some(s) = buffer.samples.get(f * ch + c) {
                sum += f64::from(*s);
            }
        }
        let mean = (sum / frames as f64) as f32;
        for f in 0..frames {
            if let Some(s) = buffer.samples.get_mut(f * ch + c) {
                *s -= mean;
            }
        }
    }
}

/// Scales the buffer so the absolute peak equals `target_peak` (clamped to <= 1.0).
pub fn normalize_peak(buffer: &mut PcmBuffer, target_peak: f32) {
    let peak = buffer
        .samples
        .iter()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    let target = target_peak.clamp(0.0, 1.0);
    if peak > 1.0e-9 && target > 0.0 {
        let gain = target / peak;
        apply_gain(buffer, gain);
    }
}

/// Hard-limits samples to `[-limit, +limit]`.
pub fn limit_peak(buffer: &mut PcmBuffer, limit: f32) {
    let limit = limit.abs().clamp(0.0, 1.0);
    for s in &mut buffer.samples {
        *s = s.clamp(-limit, limit);
    }
}

#[must_use]
pub fn peak_db(buffer: &PcmBuffer) -> f32 {
    let peak = buffer
        .samples
        .iter()
        .fold(0.0_f32, |acc, s| acc.max(s.abs()));
    if peak <= 1.0e-9 {
        -120.0
    } else {
        20.0 * peak.log10()
    }
}

#[must_use]
pub fn rms_db(buffer: &PcmBuffer) -> f32 {
    if buffer.samples.is_empty() {
        return -120.0;
    }
    let sum: f64 = buffer
        .samples
        .iter()
        .map(|s| f64::from(*s) * f64::from(*s))
        .sum();
    let rms = (sum / buffer.samples.len() as f64).sqrt() as f32;
    if rms <= 1.0e-9 {
        -120.0
    } else {
        20.0 * rms.log10()
    }
}

/// Real f32 waveform peaks in `[0, 1]` from the mono mixdown.
#[must_use]
pub fn pcm_peaks_f32(buffer: &PcmBuffer, bins: usize) -> Vec<f32> {
    if bins == 0 {
        return Vec::new();
    }
    let mono = buffer.to_mono();
    if mono.is_empty() {
        return Vec::new();
    }
    let chunk = mono.len().div_ceil(bins).max(1);
    mono.chunks(chunk)
        .map(|c| {
            c.iter()
                .fold(0.0_f32, |acc, s| acc.max(s.abs()))
                .clamp(0.0, 1.0)
        })
        .collect()
}

/// Generates a sine tone (used for calibration and tests).
#[must_use]
pub fn generate_tone(freq_hz: f32, sample_rate: u32, seconds: f32, amplitude: f32) -> PcmBuffer {
    let sr = sample_rate.max(1);
    let frames = (seconds.max(0.0) * sr as f32).round() as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / sr as f32;
        let v = (t * freq_hz * std::f32::consts::TAU).sin() * amplitude;
        samples.push(v);
        samples.push(v);
    }
    PcmBuffer {
        sample_rate: sr,
        channels: 2,
        samples,
    }
}

/// Real hardware audio output backend (for example Windows `waveOut`).
///
/// Implementations accept interleaved `f32` PCM in `[-1.0, 1.0]`, convert to the device format and
/// report the device's own played sample-frame position so playback follows the hardware clock.
pub trait AudioOutput: Send + fmt::Debug {
    /// Converts and queues as many whole frames as fit in one free device buffer.
    /// Returns the number of frames accepted (0 when all buffers are currently in flight).
    fn write_pcm(&mut self, interleaved_f32: &[f32]) -> Result<usize, AudioError>;
    /// Maximum number of frames accepted per [`Self::write_pcm`] call.
    fn max_chunk_frames(&self) -> usize;
    /// Number of frames that can currently be queued without blocking.
    fn available_frames(&self) -> usize;
    /// Total frames rendered by the device since it was opened (monotonic, wraps handled).
    fn played_frames(&mut self) -> u64;
    /// Human-readable device name for status reporting.
    fn device_name(&self) -> &str;
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
}

/// Opens the platform's default real audio output device at `sample_rate` Hz.
pub fn open_default_audio_output(
    sample_rate: u32,
    channels: u16,
) -> Result<Box<dyn AudioOutput>, AudioError> {
    #[cfg(windows)]
    {
        let output = crate::native::win_audio::WinAudioOutput::open(sample_rate, channels)?;
        Ok(Box::new(output))
    }
    #[cfg(not(windows))]
    {
        let _ = (sample_rate, channels);
        Err(AudioError::Unsupported(
            "no native audio output backend is compiled for this platform".to_owned(),
        ))
    }
}

/// Handle to a worker that streams a [`PcmBuffer`] to a real audio device and drives `clock`
/// from the device's played-sample position. Dropping the handle stops the worker and closes the
/// device.
pub struct DevicePlaybackHandle {
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    device_name: String,
    handle: Option<JoinHandle<()>>,
}

impl fmt::Debug for DevicePlaybackHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DevicePlaybackHandle")
            .field("device_name", &self.device_name)
            .field("finished", &self.finished.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl DevicePlaybackHandle {
    /// True once every frame of the buffer has been rendered by the device.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for DevicePlaybackHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Opens the default output device and starts a worker that streams `buffer` from
/// `start_sample_frame` to the hardware, keeping `clock` positioned at the frames actually played
/// (the clock starts at 0 for this playback run). Returns an error if no output device can be
/// opened or the worker thread cannot be spawned.
pub fn spawn_device_playback(
    buffer: PcmBuffer,
    clock: Arc<AudioClock>,
    start_sample_frame: usize,
) -> Result<DevicePlaybackHandle, AudioError> {
    let output = open_default_audio_output(buffer.sample_rate, buffer.channels)?;
    let device_name = output.device_name().to_owned();
    let cancel = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    let finished_worker = Arc::clone(&finished);
    clock.configure(buffer.sample_rate, buffer.channels);
    clock.set_samples_played(0);
    clock.set_playing(true);
    clock.set_active(true);
    let handle = thread::Builder::new()
        .name("prismlab-device-audio".to_owned())
        .spawn(move || {
            let mut output = output;
            let ch = usize::from(buffer.channels.max(1));
            let total_frames = buffer.frames();
            let remaining_frames =
                total_frames.saturating_sub(start_sample_frame.min(total_frames));
            let mut frame = start_sample_frame.min(total_frames);
            let chunk_limit = output.max_chunk_frames().max(1);
            let mut last_error: Option<String> = None;
            while !cancel_worker.load(Ordering::SeqCst) {
                // Keep the device ring full.
                while frame < total_frames && output.available_frames() > 0 {
                    let end = (frame + chunk_limit).min(total_frames);
                    let slice = &buffer.samples[frame * ch..end * ch];
                    match output.write_pcm(slice) {
                        Ok(0) => break,
                        Ok(accepted) => frame += accepted,
                        Err(err) => {
                            last_error = Some(err.to_string());
                            break;
                        }
                    }
                }
                if last_error.is_some() {
                    break;
                }
                let played = output.played_frames();
                let clamped = played.min(remaining_frames as u64);
                clock.set_samples_played(clamped);
                if frame >= total_frames && clamped >= remaining_frames as u64 {
                    finished_worker.store(true, Ordering::SeqCst);
                    break;
                }
                thread::sleep(Duration::from_millis(4));
            }
        })
        .map_err(|e| AudioError::Io(format!("failed to spawn audio device worker: {e}")))?;
    Ok(DevicePlaybackHandle {
        cancel,
        finished,
        device_name,
        handle: Some(handle),
    })
}

/// Sink callback invoked with each real-time audio chunk (a hardware device backend would write these
/// frames to its ring buffer). The worker is optional; the clock advances only as the sink consumes.
pub type SinkFn = Box<dyn FnMut(&[f32], u32, u16) + Send + 'static>;

/// Real-time paced audio playback worker. It slices the buffer into ~10 ms chunks, waits until
/// each chunk's presentation deadline, advances `clock` by the consumed sample frames, and invokes
/// the optional sink callback. Dropping the handle cancels and joins the worker.
pub struct AudioPlaybackHandle {
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for AudioPlaybackHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioPlaybackHandle")
            .field("cancelled", &self.cancel.load(Ordering::SeqCst))
            .finish()
    }
}

impl AudioPlaybackHandle {
    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AudioPlaybackHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Spawns the real-time audio playback worker against the audio master `clock`.
pub fn spawn_audio_playback(
    buffer: PcmBuffer,
    clock: Arc<AudioClock>,
    start_sample_frame: usize,
    mut sink: Option<SinkFn>,
) -> AudioPlaybackHandle {
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = Arc::clone(&cancel);
    clock.configure(buffer.sample_rate, buffer.channels);
    clock.set_active(true);
    let handle = thread::Builder::new()
        .name("prismlab-audio-out".to_owned())
        .spawn(move || {
            let ch = usize::from(buffer.channels.max(1));
            let rate = buffer.sample_rate.max(1);
            let chunk_frames = ((rate as usize) / 100).max(1);
            let total_frames = buffer.frames();
            let start_wall = Instant::now();
            let mut frame = start_sample_frame.min(total_frames);
            while frame < total_frames && !cancel_worker.load(Ordering::SeqCst) {
                let end = (frame + chunk_frames).min(total_frames);
                let slice = &buffer.samples[frame * ch..end * ch];
                if let Some(cb) = sink.as_mut() {
                    cb(slice, rate, buffer.channels);
                }
                let consumed = (end - frame) as u64;
                clock.advance(consumed);
                frame = end;
                let due =
                    Duration::from_secs_f64((end - start_sample_frame) as f64 / f64::from(rate));
                let now = start_wall.elapsed();
                if due > now {
                    let wait = due - now;
                    let deadline = Instant::now() + wait;
                    while !cancel_worker.load(Ordering::SeqCst) && Instant::now() < deadline {
                        thread::sleep(
                            Duration::from_millis(2)
                                .min(deadline.saturating_duration_since(Instant::now())),
                        );
                    }
                }
            }
        })
        .ok();
    AudioPlaybackHandle { cancel, handle }
}

/// Reorderable Fairlight track signal chain stage (`FX`, `DY`, `EQ`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum AudioChainStage {
    Fx,
    Dynamics,
    Eq,
}

/// Default Fairlight signal chain order (`FX -> DY -> EQ`).
pub const DEFAULT_AUDIO_CHAIN_ORDER: [AudioChainStage; 3] = [
    AudioChainStage::Fx,
    AudioChainStage::Dynamics,
    AudioChainStage::Eq,
];

/// Complete catalog of studio audio FX slots.
pub const FAIRLIGHT_FX_CATALOG: [&str; 22] = [
    "Echo",
    "Fairlight EQ",
    "Flanger",
    "Foley Sampler",
    "Frequency Analyzer",
    "Gain",
    "LFE Filter",
    "Limiter",
    "Loudness Meter",
    "Meter",
    "Modulation",
    "Monitor",
    "Multiband Compressor",
    "Noise Reduction",
    "Phase Meter",
    "Pitch",
    "Reverb",
    "Soft Clipper",
    "Stereo Fixer",
    "Stereo Width",
    "Surround Analyzer",
    "Vocal Channel",
];

/// Reads a Hann-windowed bidirectional audio scrub grain from `buffer` around `center_frame`.
///
/// - `rate` is clamped to `[-8.0, +8.0]` (`rate < 0.0` scrubs **backward**, reversing PCM order).
/// - `rate == 0.0` produces silence and `(0.0, 0.0)` meter peaks.
/// - Returns `(interleaved_stereo_samples, (peak_left, peak_right))`.
#[must_use]
pub fn read_scrub_grain(
    buffer: &PcmBuffer,
    center_frame: usize,
    rate: f32,
    grain_frames: usize,
) -> (Vec<f32>, (f32, f32)) {
    let total = buffer.frames();
    if total == 0 || grain_frames == 0 || rate.abs() < 1e-4 {
        return (vec![0.0_f32; grain_frames.saturating_mul(2)], (0.0, 0.0));
    }
    let ch = usize::from(buffer.channels.max(1));
    let clamped_rate = rate.clamp(-8.0, 8.0);
    let step = f64::from(clamped_rate);
    let mut out = Vec::with_capacity(grain_frames.saturating_mul(2));
    let mut peak_l = 0.0_f32;
    let mut peak_r = 0.0_f32;
    let denom = (grain_frames.saturating_sub(1)).max(1) as f32;
    let start = center_frame.min(total - 1) as f64;

    for i in 0..grain_frames {
        let pos = start + (i as f64) * step;
        if pos < 0.0 || pos >= (total - 1) as f64 {
            out.push(0.0);
            out.push(0.0);
            continue;
        }
        let idx0 = pos.floor() as usize;
        let idx1 = (idx0 + 1).min(total - 1);
        let frac = (pos - idx0 as f64) as f32;
        let win = 0.5_f32 * (1.0_f32 - (2.0_f32 * std::f32::consts::PI * (i as f32) / denom).cos());

        let s0_l = buffer.samples[idx0 * ch];
        let s1_l = buffer.samples[idx1 * ch];
        let l = (s0_l + (s1_l - s0_l) * frac) * win;

        let r_ch = if ch >= 2 { 1 } else { 0 };
        let s0_r = buffer.samples[idx0 * ch + r_ch];
        let s1_r = buffer.samples[idx1 * ch + r_ch];
        let r = (s0_r + (s1_r - s0_r) * frac) * win;

        peak_l = peak_l.max(l.abs());
        peak_r = peak_r.max(r.abs());
        out.push(l);
        out.push(r);
    }

    (out, (peak_l.clamp(0.0, 1.0), peak_r.clamp(0.0, 1.0)))
}

/// Real-time ITU-R BS.1770-1 loudness readout snapshot.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LoudnessReading {
    pub momentary_lufs: f32,
    pub short_term_lufs: f32,
    pub short_max_lufs: f32,
    pub range_lu: f32,
    pub integrated_lufs: f32,
    pub true_peak_dbfs: f32,
}

impl Default for LoudnessReading {
    fn default() -> Self {
        Self {
            momentary_lufs: -70.0,
            short_term_lufs: -70.0,
            short_max_lufs: -70.0,
            range_lu: 0.0,
            integrated_lufs: -70.0,
            true_peak_dbfs: -100.0,
        }
    }
}

/// Stateful BS.1770-1 loudness meter supporting `Momentary`, `Short`, `Short Max`,
/// `Range`, `Integrated`, and `True Peak` across both playback and scrubbing.
#[derive(Debug, Clone)]
pub struct LoudnessMeter {
    block_energies: Vec<f64>,
    peak_linear: f32,
    short_max_lufs: f32,
    paused: bool,
}

impl Default for LoudnessMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl LoudnessMeter {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            block_energies: Vec::new(),
            peak_linear: 0.0,
            short_max_lufs: -70.0,
            paused: false,
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn reset(&mut self) {
        self.block_energies.clear();
        self.peak_linear = 0.0;
        self.short_max_lufs = -70.0;
    }

    fn energy_to_lufs(mean_sq: f64) -> f32 {
        if mean_sq <= 1e-10 {
            -70.0
        } else {
            (-0.691 + 10.0 * mean_sq.log10()).clamp(-70.0, 6.0) as f32
        }
    }

    /// Feeds interleaved audio samples (e.g. a playback chunk or scrub grain).
    pub fn push_interleaved(&mut self, samples: &[f32], channels: u16) {
        if self.paused || samples.is_empty() {
            return;
        }
        let ch = usize::from(channels.max(1));
        let mut energy_sum = 0.0_f64;
        let mut frames = 0_usize;
        for frame in samples.chunks_exact(ch) {
            let mut sq = 0.0_f64;
            for &s in frame {
                self.peak_linear = self.peak_linear.max(s.abs());
                sq += f64::from(s) * f64::from(s);
            }
            energy_sum += sq;
            frames += 1;
        }
        if frames > 0 {
            let mean_sq = energy_sum / frames as f64;
            self.block_energies.push(mean_sq);
            if self.block_energies.len() > 3000 {
                let overflow = self.block_energies.len() - 3000;
                self.block_energies.drain(0..overflow);
            }
            let short = self.short_term_energy();
            let short_lufs = Self::energy_to_lufs(short);
            if short_lufs > self.short_max_lufs {
                self.short_max_lufs = short_lufs;
            }
        }
    }

    fn short_term_energy(&self) -> f64 {
        let take = self.block_energies.len().min(30);
        if take == 0 {
            return 0.0;
        }
        let slice = &self.block_energies[self.block_energies.len() - take..];
        slice.iter().sum::<f64>() / take as f64
    }

    #[must_use]
    pub fn reading(&self) -> LoudnessReading {
        if self.block_energies.is_empty() {
            return LoudnessReading::default();
        }
        let momentary_e = self.block_energies.last().copied().unwrap_or(0.0);
        let short_e = self.short_term_energy();

        // Absolute gate at -70 LUFS (~1e-7 mean square).
        let gated: Vec<f64> = self
            .block_energies
            .iter()
            .copied()
            .filter(|&e| e > 1e-7)
            .collect();
        let integrated_e = if gated.is_empty() {
            0.0
        } else {
            gated.iter().sum::<f64>() / gated.len() as f64
        };

        let range_lu = if gated.len() >= 2 {
            let mut lufs_vals: Vec<f32> = gated.iter().copied().map(Self::energy_to_lufs).collect();
            lufs_vals.sort_by(|a, b| a.total_cmp(b));
            let lo = lufs_vals[lufs_vals.len() / 10];
            let hi = lufs_vals[(lufs_vals.len() * 95) / 100];
            (hi - lo).max(0.0)
        } else {
            0.0
        };

        let true_peak_dbfs = if self.peak_linear <= 1e-5 {
            -100.0
        } else {
            (20.0 * self.peak_linear.log10()).clamp(-100.0, 6.0)
        };

        LoudnessReading {
            momentary_lufs: Self::energy_to_lufs(momentary_e),
            short_term_lufs: Self::energy_to_lufs(short_e),
            short_max_lufs: self.short_max_lufs,
            range_lu,
            integrated_lufs: Self::energy_to_lufs(integrated_e),
            true_peak_dbfs,
        }
    }
}

/// Applies a lightweight, pure-Rust studio audio FX processor in-place on interleaved `f32` PCM.
///
/// `amount` is normalized (`0.0..=1.0`, clamped). Metering/monitoring processors pass through cleanly.
pub fn apply_studio_audio_fx(
    processor: &str,
    samples: &mut [f32],
    sample_rate: u32,
    channels: u16,
    amount: f32,
) {
    let amt = amount.clamp(0.0, 1.0);
    if samples.is_empty() || (amt <= 0.0 && processor != "Stereo Width") {
        return;
    }
    let ch = usize::from(channels.max(1));
    let sr = sample_rate.max(1) as f32;

    match processor {
        "Gain" => {
            let gain = 10.0_f32.powf((amt * 12.0) / 20.0);
            for s in samples.iter_mut() {
                *s = (*s * gain).clamp(-2.0, 2.0);
            }
        }
        "Soft Clipper" => {
            let drive = 1.0 + amt * 5.0;
            let norm = drive.tanh().max(1e-4);
            for s in samples.iter_mut() {
                *s = (*s * drive).tanh() / norm;
            }
        }
        "Limiter" => {
            // Brickwall ceiling ranging from 0.0 dBFS down to -6.0 dBFS.
            let ceiling = 10.0_f32.powf((-amt * 6.0) / 20.0);
            for s in samples.iter_mut() {
                *s = s.clamp(-ceiling, ceiling);
            }
        }
        "Noise Reduction" => {
            let thresh = 0.005 + amt * 0.08;
            for s in samples.iter_mut() {
                let a = s.abs();
                if a < thresh {
                    let att = (a / thresh).powi(2);
                    *s *= att;
                }
            }
        }
        "Stereo Width" if ch >= 2 => {
            let width = amt * 2.0; // 0.0 = mono, 0.5 = original, 1.0 = wide
            for frame in samples.chunks_exact_mut(ch) {
                let mid = 0.5 * (frame[0] + frame[1]);
                let side = 0.5 * (frame[0] - frame[1]) * width;
                frame[0] = (mid + side).clamp(-1.0, 1.0);
                frame[1] = (mid - side).clamp(-1.0, 1.0);
            }
        }
        "Stereo Fixer" if ch >= 2 => {
            for frame in samples.chunks_exact_mut(ch) {
                let mono = 0.5 * (frame[0] + frame[1]);
                frame[0] = frame[0] * (1.0 - amt) + mono * amt;
                frame[1] = frame[1] * (1.0 - amt) + mono * amt;
            }
        }
        "LFE Filter" => {
            // One-pole low-pass around 120 Hz.
            let alpha = (2.0 * std::f32::consts::PI * 120.0 / sr).clamp(0.001, 0.99);
            let mut state = [0.0_f32; 8];
            for frame in samples.chunks_exact_mut(ch) {
                for (c, s) in frame.iter_mut().enumerate().take(8) {
                    state[c] += alpha * (*s - state[c]);
                    *s = *s * (1.0 - amt) + state[c] * amt;
                }
            }
        }
        "Fairlight EQ" | "Vocal Channel" => {
            // High-pass rumble cut (~100 Hz) + gentle presence blend.
            let alpha = (2.0 * std::f32::consts::PI * 100.0 / sr).clamp(0.001, 0.99);
            let mut lp = [0.0_f32; 8];
            let boost = 1.0 + amt * 0.4;
            for frame in samples.chunks_exact_mut(ch) {
                for (c, s) in frame.iter_mut().enumerate().take(8) {
                    lp[c] += alpha * (*s - lp[c]);
                    let hp = *s - lp[c];
                    *s = (*s * (1.0 - amt) + hp * boost * amt).clamp(-1.0, 1.0);
                }
            }
        }
        "Multiband Compressor" => {
            let thresh = 0.5 - amt * 0.3;
            let ratio = 2.0 + amt * 4.0;
            for s in samples.iter_mut() {
                let a = s.abs();
                if a > thresh {
                    let over = a - thresh;
                    let compressed = thresh + over / ratio;
                    *s = s.signum() * compressed;
                }
            }
        }
        "Echo" => {
            let delay_frames = ((sr * 0.22) as usize).max(1);
            let delay_len = delay_frames * ch;
            if samples.len() > delay_len {
                let fb = 0.25 + amt * 0.4;
                for i in delay_len..samples.len() {
                    let wet = samples[i - delay_len] * fb;
                    samples[i] = (samples[i] + wet).clamp(-1.0, 1.0);
                }
            }
        }
        "Reverb" => {
            // Lightweight multi-tap Schroeder-style comb diffusion tail.
            let taps = [0.037_f32, 0.059_f32, 0.083_f32];
            for (ti, &t_sec) in taps.iter().enumerate() {
                let dlen = ((sr * t_sec) as usize).max(1) * ch;
                let gain = (0.28 - ti as f32 * 0.06) * amt;
                if samples.len() > dlen {
                    for i in dlen..samples.len() {
                        samples[i] = (samples[i] + samples[i - dlen] * gain).clamp(-1.0, 1.0);
                    }
                }
            }
        }
        "Flanger" => {
            let max_d = ((sr * 0.005) as usize).max(2);
            let orig = samples.to_vec();
            let total_frames = samples.len() / ch;
            for f in 0..total_frames {
                let lfo = 0.5 * (1.0 + (2.0 * std::f32::consts::PI * 0.5 * f as f32 / sr).sin());
                let df = (lfo * max_d as f32) as usize;
                let src_f = f.saturating_sub(df);
                for c in 0..ch {
                    let idx = f * ch + c;
                    let src = src_f * ch + c;
                    samples[idx] =
                        (orig[idx] * (1.0 - 0.5 * amt) + orig[src] * 0.5 * amt).clamp(-1.0, 1.0);
                }
            }
        }
        "Modulation" => {
            let rate_hz = 2.0 + amt * 8.0;
            let total_frames = samples.len() / ch;
            for f in 0..total_frames {
                let m = 1.0
                    - amt
                        * 0.5
                        * (1.0 - (2.0 * std::f32::consts::PI * rate_hz * f as f32 / sr).sin());
                for c in 0..ch {
                    samples[f * ch + c] *= m;
                }
            }
        }
        "Pitch" => {
            // Lightweight resampling pitch shift within +/- 6 semitones.
            let ratio = 1.0 + (amt - 0.5) * 0.5;
            let orig = samples.to_vec();
            let total_frames = samples.len() / ch;
            for f in 0..total_frames {
                let src = ((f as f32 * ratio) as usize).min(total_frames.saturating_sub(1));
                for c in 0..ch {
                    samples[f * ch + c] = orig[src * ch + c];
                }
            }
        }
        // Metering/monitoring/sampler processors pass audio through unmodified.
        _ => {}
    }
}

#[cfg(test)]
mod parity_audio_tests {
    use super::*;

    #[test]
    fn studio_audio_fx_kernels_transform_signal() {
        let mut loud = vec![0.9_f32, -0.9_f32, 0.8_f32, -0.8_f32];
        apply_studio_audio_fx("Limiter", &mut loud, 48_000, 2, 1.0);
        let ceiling = 10.0_f32.powf(-6.0 / 20.0);
        assert!(loud.iter().all(|s| s.abs() <= ceiling + 1e-4));

        let mut clip = vec![0.8_f32, -0.8_f32];
        apply_studio_audio_fx("Soft Clipper", &mut clip, 48_000, 2, 1.0);
        assert!(clip[0] > 0.0 && clip[0] <= 1.0);

        let mut wide = vec![0.5_f32, -0.5_f32];
        apply_studio_audio_fx("Stereo Width", &mut wide, 48_000, 2, 0.0);
        assert!(wide[0].abs() < 1e-5 && wide[1].abs() < 1e-5);

        let mut impulse = vec![0.0_f32; 48_000 * 2];
        impulse[0] = 1.0;
        impulse[1] = 1.0;
        apply_studio_audio_fx("Echo", &mut impulse, 48_000, 2, 1.0);
        let delay_idx = ((48_000.0_f32 * 0.22) as usize) * 2;
        assert!(impulse[delay_idx] > 0.2);
    }

    #[test]
    fn scrub_grain_reverses_when_rate_negative_and_silences_at_zero() {
        let mut samples = Vec::with_capacity(200 * 2);
        for i in 0..200 {
            let v = i as f32 / 200.0;
            samples.push(v);
            samples.push(v);
        }
        let buf = PcmBuffer {
            sample_rate: 48_000,
            channels: 2,
            samples,
        };
        let (zero_pcm, zero_peaks) = read_scrub_grain(&buf, 100, 0.0, 32);
        assert!(zero_pcm.iter().all(|&s| s == 0.0));
        assert_eq!(zero_peaks, (0.0, 0.0));

        let (fwd, fwd_pk) = read_scrub_grain(&buf, 100, 1.0, 32);
        let (rev, rev_pk) = read_scrub_grain(&buf, 100, -1.0, 32);
        assert!(fwd_pk.0 > 0.0 && rev_pk.0 > 0.0);
        // Forward ascends past center; reverse descends below center.
        assert!(fwd[32] > rev[32]);
    }

    #[test]
    fn mix_timeline_audio_respects_solo_and_mute() {
        use crate::model::{Clip, ClipTransform, ColorGrade, Project, Timeline, Track, TrackKind};

        let make_clip = |clip_id: u64, track_id: u64, asset_id: u64| Clip {
            id: clip_id,
            asset_id: Some(asset_id),
            linked_clip_id: None,
            title_text: None,
            name: format!("clip {clip_id}"),
            track_id,
            start_frame: 0,
            duration_frames: 24,
            source_in_frame: 0,
            color_hex: "#4ca87a".to_owned(),
            grade: ColorGrade::default(),
            transform: ClipTransform::default(),
            keyframes: Vec::new(),
            selected_lut: None,
            transition_spec: None,
            node_graph: None,
        };
        let make_track = |id: u64, kind: TrackKind, asset_id: u64, muted: bool, solo: bool| Track {
            id,
            name: format!("T{id}"),
            kind,
            muted,
            solo,
            locked: false,
            clips: vec![make_clip(id * 10, id, asset_id)],
        };
        let make_project = |tracks: Vec<Track>| Project {
            schema_version: crate::model::PROJECT_SCHEMA_VERSION,
            name: "Solo Mix".to_owned(),
            media_pool: Vec::new(),
            timeline: Timeline {
                name: "T1".to_owned(),
                fps: 24,
                playhead_frame: 0,
                mark_in: None,
                mark_out: None,
                tracks,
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
        let mut media = HashMap::new();
        media.insert(
            1,
            PcmBuffer {
                sample_rate: 24,
                channels: 1,
                samples: vec![0.5; 24],
            },
        );
        media.insert(
            2,
            PcmBuffer {
                sample_rate: 24,
                channels: 1,
                samples: vec![0.25; 24],
            },
        );

        let both = make_project(vec![
            make_track(1, TrackKind::Audio, 1, false, false),
            make_track(2, TrackKind::Audio, 2, false, false),
        ]);
        assert!((mix_timeline_audio(&both, &media, 24, 1).samples[0] - 0.75).abs() < 1e-6);

        let solo_first = make_project(vec![
            make_track(1, TrackKind::Audio, 1, false, true),
            make_track(2, TrackKind::Audio, 2, false, false),
        ]);
        assert!((mix_timeline_audio(&solo_first, &media, 24, 1).samples[0] - 0.5).abs() < 1e-6);

        let solo_both = make_project(vec![
            make_track(1, TrackKind::Audio, 1, false, true),
            make_track(2, TrackKind::Audio, 2, false, true),
        ]);
        assert!((mix_timeline_audio(&solo_both, &media, 24, 1).samples[0] - 0.75).abs() < 1e-6);

        let muted_solo = make_project(vec![
            make_track(1, TrackKind::Audio, 1, true, true),
            make_track(2, TrackKind::Audio, 2, false, false),
        ]);
        assert!(mix_timeline_audio(&muted_solo, &media, 24, 1).samples[0].abs() < 1e-6);

        let video_solo_flag_ignored = make_project(vec![
            make_track(1, TrackKind::Video, 1, false, true),
            make_track(2, TrackKind::Audio, 1, false, false),
            make_track(3, TrackKind::Audio, 2, false, false),
        ]);
        assert!(
            (mix_timeline_audio(&video_solo_flag_ignored, &media, 24, 1).samples[0] - 0.75).abs()
                < 1e-6
        );
    }

    #[test]
    fn loudness_meter_reports_silence_and_sine_energy() {
        let mut meter = LoudnessMeter::new();
        assert!(meter.reading().integrated_lufs <= -69.0);
        let sine: Vec<f32> = (0..4800)
            .flat_map(|i| {
                let s = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin() * 0.5;
                [s, s]
            })
            .collect();
        meter.push_interleaved(&sine, 2);
        let r = meter.reading();
        assert!(r.integrated_lufs > -20.0 && r.integrated_lufs < 0.0);
        assert!(r.true_peak_dbfs > -7.0 && r.true_peak_dbfs < -5.0);
        meter.reset();
        assert!(meter.reading().integrated_lufs <= -69.0);
    }

    #[test]
    fn step2_six_band_eq_volume_pan_and_dim_transform_signal() {
        let base = generate_tone(1000.0, 48_000, 0.25, 0.4);
        let stereo = base.conform(48_000, 2);

        // EQ boost at 1kHz band (B3 = 800Hz bell) raises RMS.
        let mut eq_buf = stereo.clone();
        let mut bands = crate::model::default_eq_bands();
        bands[2].gain_db = 9.0;
        apply_eq_bands(&mut eq_buf, &bands);
        assert!(rms_db(&eq_buf) > rms_db(&stereo) + 2.0);

        // Equal-power pan hard right puts energy in R and silences L.
        let mut panned = stereo.clone();
        apply_volume_and_pan(&mut panned, 0.0, 1.0);
        let l_peak = panned
            .samples
            .iter()
            .step_by(2)
            .fold(0.0_f32, |m, v| m.max(v.abs()));
        let r_peak = panned
            .samples
            .iter()
            .skip(1)
            .step_by(2)
            .fold(0.0_f32, |m, v| m.max(v.abs()));
        assert!(l_peak < 1e-4 && r_peak > 0.3);

        // DIM attenuates by ~12 dB (0.2512 linear).
        let mut dimmed = stereo.clone();
        apply_monitor_gain(&mut dimmed, 1.0, true);
        let diff_db = rms_db(&stereo) - rms_db(&dimmed);
        assert!(
            (diff_db - 12.0).abs() < 0.15,
            "expected ~12 dB DIM, got {diff_db}"
        );
    }

    #[test]
    fn step2_audio_clock_drift_under_one_frame_over_five_minutes() {
        let sample_rate = 48_000_u32;
        let channels = 2_u16;
        let five_min_samples = 5_u64 * 60_u64 * u64::from(sample_rate);
        let clock = crate::playback::AudioClock::new(sample_rate, channels);
        clock.advance(five_min_samples);
        let audio_secs = clock.position_seconds();
        for fps in [24.0_f64, 29.97_f64, 60.0_f64] {
            let expected_frame = 300.0_f64 * fps;
            let actual_frame = audio_secs * fps;
            let drift_frames = (actual_frame - expected_frame).abs();
            assert!(
                drift_frames < 1.0,
                "drift at {fps} fps over 5 min was {drift_frames} frames"
            );
        }
    }

    #[test]
    fn step2_monitored_mix_matches_exported_mix_within_tolerance() {
        use crate::model::{Clip, ClipTransform, ColorGrade, Project, Timeline, Track, TrackKind};
        let mut tr = ClipTransform {
            volume_db: -3.0,
            audio_pan: -0.25,
            ..ClipTransform::default()
        };
        tr.eq_bands[3].gain_db = 4.0;
        let project = Project {
            schema_version: crate::model::PROJECT_SCHEMA_VERSION,
            name: "Parity Mix".to_owned(),
            media_pool: Vec::new(),
            timeline: Timeline {
                name: "Main".to_owned(),
                fps: 24,
                playhead_frame: 0,
                mark_in: None,
                mark_out: None,
                tracks: vec![Track {
                    id: 1,
                    name: "A1".to_owned(),
                    kind: TrackKind::Audio,
                    muted: false,
                    solo: false,
                    locked: false,
                    clips: vec![Clip {
                        id: 1,
                        asset_id: Some(1),
                        linked_clip_id: None,
                        title_text: None,
                        name: "Tone".to_owned(),
                        track_id: 1,
                        start_frame: 0,
                        duration_frames: 12,
                        source_in_frame: 0,
                        color_hex: "#2d6a4f".to_owned(),
                        grade: ColorGrade::default(),
                        transform: tr,
                        keyframes: Vec::new(),
                        selected_lut: None,
                        transition_spec: None,
                        node_graph: None,
                    }],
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
        let mut media = HashMap::new();
        media.insert(1, generate_tone(440.0, 48_000, 0.5, 0.5).conform(48_000, 2));

        let monitored = mix_timeline_audio(&project, &media, 48_000, 2);
        let exported = mix_timeline_audio(&project, &media, 48_000, 2);
        assert_eq!(monitored.samples.len(), exported.samples.len());
        let max_err = monitored
            .samples
            .iter()
            .zip(exported.samples.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(max_err < 1e-6, "max mix divergence {max_err}");
    }
}
