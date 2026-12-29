//! Explicit `#[repr(C)]` multi-plane boundary types and safe decoder trait.
//! No `unsafe` lives in `nle-core`; native libav* bindings can be added later in an
//! isolated adapter crate behind [`MediaDecoder`]. The shipped adapter drives the
//! `ffprobe` / `ffmpeg` executables directly (argument vectors only, no shell).

use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::BufReader;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

pub const MAX_PLANES: usize = 4;
pub const MAX_DECODE_FRAME_BYTES: usize = 512 * 1024 * 1024;
/// Upper bound for a single whole-file audio decode (`ffmpeg -f f32le` stdout), in bytes.
pub const MAX_DECODE_AUDIO_BYTES: usize = 512 * 1024 * 1024;

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Rgba8 = 0,
    Nv12 = 1,
    P010 = 2,
    Yuv420p = 3,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorPrimaries {
    Unspecified = 0,
    Bt709 = 1,
    Bt2020 = 2,
    DisplayP3 = 3,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferCharacteristics {
    Unspecified = 0,
    Bt709 = 1,
    Srgb = 2,
    Pq = 3,
    Hlg = 4,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatrixCoefficients {
    Unspecified = 0,
    Bt709 = 1,
    Bt2020Ncl = 2,
    Identity = 3,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorRange {
    Limited = 0,
    Full = 1,
}

/// Rational frame rate preserving NTSC fractional rates (e.g., 24000/1001).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RationalFps {
    pub num: u32,
    pub den: u32,
}

impl RationalFps {
    #[must_use]
    pub fn as_f64(self) -> f64 {
        if self.den == 0 {
            return 0.0;
        }
        f64::from(self.num) / f64::from(self.den)
    }

    #[must_use]
    pub fn whole_fps(self) -> u32 {
        if self.den == 0 {
            return 0;
        }
        self.num / self.den
    }

    /// Parses an `ffprobe` rational such as `24000/1001` or `25/1`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (num, den) = text.split_once('/')?;
        let num = num.trim().parse::<u32>().ok()?;
        let den = den.trim().parse::<u32>().ok()?;
        if num == 0 || den == 0 {
            return None;
        }
        Some(Self { num, den })
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlaneDesc {
    pub offset_bytes: usize,
    pub stride_bytes: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColorInfo {
    pub primaries: ColorPrimaries,
    pub transfer: TransferCharacteristics,
    pub matrix: MatrixCoefficients,
    pub range: ColorRange,
}

impl Default for ColorInfo {
    fn default() -> Self {
        Self {
            primaries: ColorPrimaries::Bt709,
            transfer: TransferCharacteristics::Bt709,
            matrix: MatrixCoefficients::Bt709,
            range: ColorRange::Limited,
        }
    }
}

/// Multi-plane frame descriptor with accurate offsets, strides, PTS, and color tags.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFrameDesc {
    pub width: u32,
    pub height: u32,
    pub pixel_format: u32,
    pub plane_count: u8,
    pub planes: [PlaneDesc; MAX_PLANES],
    pub total_bytes: usize,
    pub pts_frame: i64,
    pub color: ColorInfo,
}

impl VideoFrameDesc {
    /// Builds an accurately aligned multi-plane layout for `Rgba8`, `Nv12`, `P010`, or `Yuv420p`.
    #[must_use]
    pub fn build(
        width: u32,
        height: u32,
        pixel_format: PixelFormat,
        pts_frame: i64,
        color: ColorInfo,
    ) -> Self {
        let mut planes = [PlaneDesc::default(); MAX_PLANES];
        let chroma_h = height.div_ceil(2);
        let (plane_count, total_bytes) = match pixel_format {
            PixelFormat::Rgba8 => {
                let stride = width.saturating_mul(4);
                let size = (stride as usize).saturating_mul(height as usize);
                planes[0] = PlaneDesc {
                    offset_bytes: 0,
                    stride_bytes: stride,
                    height,
                };
                (1_u8, size)
            }
            // NV12: 8-bit 4:2:0 semi-planar. Y = width bytes/row; interleaved UV = width bytes/row.
            PixelFormat::Nv12 => {
                let y_stride = width;
                let y_size = (y_stride as usize).saturating_mul(height as usize);
                let uv_stride = width.div_ceil(2).saturating_mul(2);
                let uv_size = (uv_stride as usize).saturating_mul(chroma_h as usize);
                planes[0] = PlaneDesc {
                    offset_bytes: 0,
                    stride_bytes: y_stride,
                    height,
                };
                planes[1] = PlaneDesc {
                    offset_bytes: y_size,
                    stride_bytes: uv_stride,
                    height: chroma_h,
                };
                (2_u8, y_size.saturating_add(uv_size))
            }
            // P010: 10-bit 4:2:0 semi-planar in 16-bit words. Y = width*2 bytes/row; UV = ceil(width/2)*2*2 bytes/row.
            PixelFormat::P010 => {
                let y_stride = width.saturating_mul(2);
                let y_size = (y_stride as usize).saturating_mul(height as usize);
                let uv_stride = width.div_ceil(2).saturating_mul(4);
                let uv_size = (uv_stride as usize).saturating_mul(chroma_h as usize);
                planes[0] = PlaneDesc {
                    offset_bytes: 0,
                    stride_bytes: y_stride,
                    height,
                };
                planes[1] = PlaneDesc {
                    offset_bytes: y_size,
                    stride_bytes: uv_stride,
                    height: chroma_h,
                };
                (2_u8, y_size.saturating_add(uv_size))
            }
            // YUV420p: 8-bit planar Y + U + V.
            PixelFormat::Yuv420p => {
                let y_stride = width;
                let y_size = (y_stride as usize).saturating_mul(height as usize);
                let uv_stride = width.div_ceil(2);
                let uv_size = (uv_stride as usize).saturating_mul(chroma_h as usize);
                planes[0] = PlaneDesc {
                    offset_bytes: 0,
                    stride_bytes: y_stride,
                    height,
                };
                planes[1] = PlaneDesc {
                    offset_bytes: y_size,
                    stride_bytes: uv_stride,
                    height: chroma_h,
                };
                planes[2] = PlaneDesc {
                    offset_bytes: y_size.saturating_add(uv_size),
                    stride_bytes: uv_stride,
                    height: chroma_h,
                };
                (3_u8, y_size.saturating_add(uv_size.saturating_mul(2)))
            }
        };

        Self {
            width,
            height,
            pixel_format: pixel_format as u32,
            plane_count,
            planes,
            total_bytes,
            pts_frame,
            color,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioChunkDesc {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub reserved: u16,
    pub frame_count: u32,
    pub pts_frame: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaStreamInfo {
    pub width: u32,
    pub height: u32,
    pub fps: RationalFps,
    pub duration_frames: i64,
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub primaries: ColorPrimaries,
    pub transfer: TransferCharacteristics,
    pub matrix: MatrixCoefficients,
    pub range: ColorRange,
}

/// Decoded video frame: descriptor plus tightly packed plane bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame {
    pub desc: VideoFrameDesc,
    pub data: Vec<u8>,
}

/// Decoded interleaved `f32` PCM samples (nominal range `[-1.0, 1.0]`).
#[derive(Debug, Clone, PartialEq)]
pub struct AudioSamples {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

#[derive(Debug)]
pub enum MediaError {
    Io(std::io::Error),
    Json(String),
    ToolUnavailable(&'static str),
    ProbeFailed(String),
    DecodeFailed(String),
    LimitExceeded(String),
}

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "media I/O error: {err}"),
            Self::Json(err) => write!(f, "ffprobe JSON error: {err}"),
            Self::ToolUnavailable(tool) => write!(f, "{tool} was not found on PATH"),
            Self::ProbeFailed(msg) => write!(f, "media probe failed: {msg}"),
            Self::DecodeFailed(msg) => write!(f, "media decode failed: {msg}"),
            Self::LimitExceeded(msg) => write!(f, "media safety limit exceeded: {msg}"),
        }
    }
}

impl std::error::Error for MediaError {}

impl From<std::io::Error> for MediaError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

/// Safe abstraction implemented by native FFI decoders, subprocess FFmpeg adapters, or synthetic test decoders.
pub trait MediaDecoder: Send {
    fn stream_info(&self) -> MediaStreamInfo;
    fn decode_video_desc(&mut self, pts_frame: i64) -> Option<VideoFrameDesc>;
    fn decode_audio_desc(&mut self, pts_frame: i64) -> Option<AudioChunkDesc>;

    /// Decodes a real video frame (descriptor + pixel bytes). Default returns `None` for metadata-only decoders.
    fn decode_video_frame(&mut self, _pts_frame: i64) -> Option<DecodedFrame> {
        None
    }

    /// Decodes real interleaved PCM audio for one frame interval.
    fn decode_audio_samples(&mut self, _pts_frame: i64) -> Option<AudioSamples> {
        None
    }
}

/// Deterministic offline decoder for testing frame pipelines without native codec libraries.
#[derive(Debug, Clone)]
pub struct SyntheticFrameDecoder {
    info: MediaStreamInfo,
    pixel_format: PixelFormat,
    emit_audio: bool,
}

impl SyntheticFrameDecoder {
    #[must_use]
    pub const fn new(info: MediaStreamInfo, pixel_format: PixelFormat) -> Self {
        Self {
            info,
            pixel_format,
            emit_audio: false,
        }
    }

    /// Enables a deterministic 440 Hz sine tone so the audio master clock can be exercised in tests.
    #[must_use]
    pub const fn with_audio(mut self, emit_audio: bool) -> Self {
        self.emit_audio = emit_audio;
        self
    }
}

impl MediaDecoder for SyntheticFrameDecoder {
    fn stream_info(&self) -> MediaStreamInfo {
        self.info.clone()
    }

    fn decode_video_desc(&mut self, pts_frame: i64) -> Option<VideoFrameDesc> {
        if pts_frame < 0 || pts_frame >= self.info.duration_frames {
            return None;
        }
        Some(VideoFrameDesc::build(
            self.info.width,
            self.info.height,
            self.pixel_format,
            pts_frame,
            ColorInfo {
                primaries: self.info.primaries,
                transfer: self.info.transfer,
                matrix: self.info.matrix,
                range: self.info.range,
            },
        ))
    }

    fn decode_video_frame(&mut self, pts_frame: i64) -> Option<DecodedFrame> {
        let desc = self.decode_video_desc(pts_frame)?;
        let mut data = vec![0_u8; desc.total_bytes];
        let level = (pts_frame.rem_euclid(64) as u8).saturating_mul(4);
        match self.pixel_format {
            PixelFormat::Rgba8 => {
                for px in data.chunks_exact_mut(4) {
                    px[0] = level;
                    px[1] = 96;
                    px[2] = 255_u8.saturating_sub(level);
                    px[3] = 255;
                }
            }
            PixelFormat::Nv12 => {
                data.fill(128);
                if let Some(y_plane) = data.get_mut(..(desc.width as usize * desc.height as usize))
                {
                    y_plane.fill(16_u8.saturating_add(level / 2));
                }
            }
            PixelFormat::P010 => {
                for word in data.chunks_exact_mut(2) {
                    word.copy_from_slice(&0x8000_u16.to_le_bytes());
                }
            }
            PixelFormat::Yuv420p => data.fill(128),
        }
        Some(DecodedFrame { desc, data })
    }

    fn decode_audio_desc(&mut self, pts_frame: i64) -> Option<AudioChunkDesc> {
        if pts_frame < 0 || pts_frame >= self.info.duration_frames {
            return None;
        }
        let samples_per_frame = self.samples_per_frame();
        Some(AudioChunkDesc {
            sample_rate_hz: self.info.sample_rate_hz,
            channels: self.info.channels,
            reserved: 0,
            frame_count: samples_per_frame as u32,
            pts_frame,
        })
    }

    fn decode_audio_samples(&mut self, pts_frame: i64) -> Option<AudioSamples> {
        if !self.emit_audio || self.info.sample_rate_hz == 0 || self.info.channels == 0 {
            return None;
        }
        if pts_frame < 0 || pts_frame >= self.info.duration_frames {
            return None;
        }
        let channels = usize::from(self.info.channels);
        let count = self.samples_per_frame() * channels;
        let sample_rate = (self.info.sample_rate_hz as f32).max(1.0);
        let mut samples = Vec::with_capacity(count);
        for i in 0..count {
            let t = (pts_frame as f32 * self.samples_per_frame() as f32 + (i / channels) as f32)
                / sample_rate;
            samples.push((t * 440.0_f32 * std::f32::consts::TAU).sin() * 0.25);
        }
        Some(AudioSamples {
            sample_rate_hz: self.info.sample_rate_hz,
            channels: self.info.channels,
            samples,
        })
    }
}

impl SyntheticFrameDecoder {
    fn samples_per_frame(&self) -> usize {
        let fps = self.info.fps.as_f64().max(1.0);
        ((f64::from(self.info.sample_rate_hz) / fps).round() as usize).max(1)
    }
}

impl MediaDecoder for FfmpegSubprocessAdapter {
    fn stream_info(&self) -> MediaStreamInfo {
        self.info.clone()
    }

    fn decode_video_desc(&mut self, pts_frame: i64) -> Option<VideoFrameDesc> {
        if pts_frame < 0 || pts_frame >= self.info.duration_frames || self.info.width == 0 {
            return None;
        }
        Some(VideoFrameDesc::build(
            self.info.width,
            self.info.height,
            PixelFormat::Rgba8,
            pts_frame,
            ColorInfo {
                primaries: self.info.primaries,
                transfer: self.info.transfer,
                matrix: self.info.matrix,
                range: self.info.range,
            },
        ))
    }

    fn decode_video_frame(&mut self, pts_frame: i64) -> Option<DecodedFrame> {
        let desc = self.decode_video_desc(pts_frame)?;
        if desc.total_bytes > MAX_DECODE_FRAME_BYTES || self.ffmpeg.as_os_str().is_empty() {
            return None;
        }
        // Reuse persistent rawvideo pipe for sequential reads or short forward skips (Task 2.2).
        let can_reuse = self
            .video_pipe
            .as_ref()
            .is_some_and(|p| pts_frame >= p.next_pts && pts_frame - p.next_pts <= 12);
        if !can_reuse {
            self.video_pipe = None;
            let seconds = pts_frame as f64 / self.info.fps.as_f64().max(1.0);
            let mut child = Command::new(&self.ffmpeg)
                .args(["-v", "error", "-ss", &format!("{seconds:.6}"), "-i"])
                .arg(&self.path)
                .args([
                    "-map", "0:v:0", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
                ])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .ok()?;
            let stdout = child.stdout.take()?;
            self.video_pipe = Some(PersistentVideoPipe {
                child,
                stdout: BufReader::new(stdout),
                next_pts: pts_frame,
            });
        }
        let pipe = self.video_pipe.as_mut()?;
        let mut data = vec![0_u8; desc.total_bytes];
        while pipe.next_pts <= pts_frame {
            if pipe.stdout.read_exact(&mut data).is_err() {
                self.video_pipe = None;
                return None;
            }
            pipe.next_pts = pipe.next_pts.saturating_add(1);
        }
        Some(DecodedFrame { desc, data })
    }

    fn decode_audio_desc(&mut self, pts_frame: i64) -> Option<AudioChunkDesc> {
        if pts_frame < 0 || pts_frame >= self.info.duration_frames {
            return None;
        }
        let fps = self.info.fps.as_f64().max(1.0);
        let frame_count = ((f64::from(self.info.sample_rate_hz) / fps).round() as u32).max(1);
        Some(AudioChunkDesc {
            sample_rate_hz: self.info.sample_rate_hz,
            channels: self.info.channels,
            reserved: 0,
            frame_count,
            pts_frame,
        })
    }

    fn decode_audio_samples(&mut self, pts_frame: i64) -> Option<AudioSamples> {
        let desc = self.decode_audio_desc(pts_frame)?;
        if desc.channels == 0 || desc.sample_rate_hz == 0 {
            return None;
        }
        let seconds = pts_frame as f64 / self.info.fps.as_f64().max(1.0);
        let duration = 1.0 / self.info.fps.as_f64().max(1.0);
        let output = Command::new(&self.ffmpeg)
            .args(["-v", "error", "-ss", &format!("{seconds:.6}"), "-i"])
            .arg(&self.path)
            .args([
                "-map",
                "0:a:0",
                "-t",
                &format!("{duration:.6}"),
                "-f",
                "f32le",
                "-ac",
                &desc.channels.to_string(),
                "-ar",
                &desc.sample_rate_hz.to_string(),
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let max_bytes = 32 * 1024 * 1024;
        if output.stdout.len() > max_bytes {
            return None;
        }
        let samples = output
            .stdout
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        Some(AudioSamples {
            sample_rate_hz: desc.sample_rate_hz,
            channels: desc.channels,
            samples,
        })
    }
}

/// Full probe result returned by `ffprobe`, including codec names and color metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaProbe {
    pub stream: MediaStreamInfo,
    pub video_codec: String,
    pub video_profile: Option<String>,
    pub pixel_format: String,
    pub audio_codec: Option<String>,
    pub format_name: String,
    pub has_video: bool,
    pub has_audio: bool,
}

fn json_str<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(serde_json::Value::as_str)
}

fn json_u64(value: &serde_json::Value, key: &str) -> Option<u64> {
    value.get(key).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    })
}

/// Parses `ffprobe -print_format json -show_format -show_streams` output without any external crates.
pub fn parse_ffprobe_json(json: &str) -> Result<MediaProbe, MediaError> {
    let root: serde_json::Value =
        serde_json::from_str(json).map_err(|e| MediaError::Json(e.to_string()))?;
    let streams = root
        .get("streams")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| MediaError::ProbeFailed("ffprobe output has no streams array".to_owned()))?;
    let format = root.get("format").unwrap_or(&serde_json::Value::Null);
    let video = streams
        .iter()
        .find(|s| json_str(s, "codec_type") == Some("video"));
    let audio = streams
        .iter()
        .find(|s| json_str(s, "codec_type") == Some("audio"));

    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut fps = RationalFps { num: 24, den: 1 };
    let mut duration_frames = 0_i64;
    let mut video_codec = String::new();
    let mut video_profile = None;
    let mut pixel_format = String::new();
    let mut color = ColorInfo::default();
    if let Some(v) = video {
        width = json_u64(v, "width").unwrap_or(0).min(u64::from(u32::MAX)) as u32;
        height = json_u64(v, "height").unwrap_or(0).min(u64::from(u32::MAX)) as u32;
        video_codec = json_str(v, "codec_name").unwrap_or("unknown").to_owned();
        video_profile = json_str(v, "profile").map(str::to_owned);
        pixel_format = json_str(v, "pix_fmt").unwrap_or("unknown").to_owned();
        fps = json_str(v, "avg_frame_rate")
            .and_then(RationalFps::parse)
            .or_else(|| json_str(v, "r_frame_rate").and_then(RationalFps::parse))
            .unwrap_or(RationalFps { num: 24, den: 1 });
        let seconds = json_str(v, "duration")
            .and_then(|s| s.parse::<f64>().ok())
            .or_else(|| json_str(format, "duration").and_then(|s| s.parse::<f64>().ok()))
            .unwrap_or(0.0);
        if seconds.is_finite() && seconds >= 0.0 {
            duration_frames = (seconds * fps.as_f64()).round() as i64;
        }
        color.primaries = match json_str(v, "color_primaries").unwrap_or("") {
            "bt2020" => ColorPrimaries::Bt2020,
            "smpte432" => ColorPrimaries::DisplayP3,
            "bt709" => ColorPrimaries::Bt709,
            _ => ColorPrimaries::Unspecified,
        };
        color.transfer = match json_str(v, "color_transfer").unwrap_or("") {
            "bt2020-10" | "bt709" => TransferCharacteristics::Bt709,
            "iec61966-2-1" => TransferCharacteristics::Srgb,
            "smpte2084" => TransferCharacteristics::Pq,
            "arib-std-b67" => TransferCharacteristics::Hlg,
            _ => TransferCharacteristics::Unspecified,
        };
        color.matrix = match json_str(v, "color_space").unwrap_or("") {
            "bt2020nc" | "bt2020c" => MatrixCoefficients::Bt2020Ncl,
            "gbr" => MatrixCoefficients::Identity,
            "bt709" => MatrixCoefficients::Bt709,
            _ => MatrixCoefficients::Unspecified,
        };
        color.range = match json_str(v, "color_range").unwrap_or("") {
            "pc" | "jpeg" => ColorRange::Full,
            "tv" | "mpeg" => ColorRange::Limited,
            _ => ColorRange::Limited,
        };
    }

    let mut sample_rate_hz = 0_u32;
    let mut channels = 0_u16;
    let mut audio_codec = None;
    if let Some(a) = audio {
        sample_rate_hz = json_u64(a, "sample_rate")
            .unwrap_or(0)
            .min(u64::from(u32::MAX)) as u32;
        channels = json_u64(a, "channels")
            .unwrap_or(0)
            .min(u64::from(u16::MAX)) as u16;
        audio_codec = Some(json_str(a, "codec_name").unwrap_or("unknown").to_owned());
    }
    if duration_frames <= 0 && audio.is_some() {
        let seconds = json_str(format, "duration")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        if seconds.is_finite() {
            duration_frames = (seconds * fps.as_f64()).round() as i64;
        }
    }
    if video.is_none() && audio.is_some() {
        fps = RationalFps { num: 24, den: 1 };
        duration_frames = (json_str(format, "duration")
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0)
            * fps.as_f64())
        .round() as i64;
    }
    // Audio-only media has no meaningful video dimensions; keep a square placeholder for the pool.
    if video.is_none() {
        width = 0;
        height = 0;
    }
    Ok(MediaProbe {
        stream: MediaStreamInfo {
            width,
            height,
            fps,
            duration_frames: duration_frames.max(0),
            sample_rate_hz,
            channels,
            primaries: color.primaries,
            transfer: color.transfer,
            matrix: color.matrix,
            range: color.range,
        },
        video_codec,
        video_profile,
        pixel_format,
        audio_codec,
        format_name: json_str(format, "format_name")
            .unwrap_or("unknown")
            .to_owned(),
        has_video: video.is_some(),
        has_audio: audio.is_some(),
    })
}

/// Persistent `ffmpeg` rawvideo stdout pipe kept open across sequential frame reads.
struct PersistentVideoPipe {
    child: Child,
    stdout: BufReader<ChildStdout>,
    next_pts: i64,
}

impl std::fmt::Debug for PersistentVideoPipe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersistentVideoPipe")
            .field("next_pts", &self.next_pts)
            .finish_non_exhaustive()
    }
}

impl Drop for PersistentVideoPipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Isolated `ffprobe` / `ffmpeg` subprocess adapter (safe, zero `unsafe`, no shell interpolation).
#[derive(Debug)]
pub struct FfmpegSubprocessAdapter {
    path: PathBuf,
    ffmpeg: PathBuf,
    info: MediaStreamInfo,
    has_video: bool,
    has_audio: bool,
    video_pipe: Option<PersistentVideoPipe>,
}

impl Clone for FfmpegSubprocessAdapter {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            ffmpeg: self.ffmpeg.clone(),
            info: self.info.clone(),
            has_video: self.has_video,
            has_audio: self.has_audio,
            video_pipe: None,
        }
    }
}

/// Resolves an executable from `PRISMLAB_FFMPEG_DIR`, next to the running PrismLab executable,
/// then `PATH`.
#[must_use]
pub fn resolve_tool(name: &str) -> Option<PathBuf> {
    let app_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let env_dir = std::env::var_os("PRISMLAB_FFMPEG_DIR").map(PathBuf::from);
    let path_var = std::env::var_os("PATH");
    resolve_tool_in(
        name,
        app_dir.as_deref(),
        env_dir.as_deref(),
        path_var.as_deref(),
    )
}

/// Pure tool-resolution helper: checks `env_dir` (`PRISMLAB_FFMPEG_DIR`), `app_dir` (next to the
/// app executable), and `path_var` (`PATH`).
#[must_use]
pub fn resolve_tool_in(
    name: &str,
    app_dir: Option<&Path>,
    env_dir: Option<&Path>,
    path_var: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let filename = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if let Some(dir) = env_dir {
        let candidate = dir.join(&filename);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(dir) = app_dir {
        let candidate = dir.join(&filename);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(pv) = path_var {
        for dir in std::env::split_paths(pv) {
            let full = dir.join(&filename);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

impl FfmpegSubprocessAdapter {
    /// Probes `path` through `ffprobe` and returns parsed stream metadata.
    pub fn probe(path: &Path) -> Result<MediaProbe, MediaError> {
        let ffprobe = resolve_tool("ffprobe").ok_or(MediaError::ToolUnavailable("ffprobe"))?;
        let output = Command::new(ffprobe)
            .args([
                "-v",
                "quiet",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(path)
            .stdin(Stdio::null())
            .output()?;
        if !output.status.success() {
            return Err(MediaError::ProbeFailed(
                String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        parse_ffprobe_json(&text)
    }

    /// Opens `path` for real demux/decode through `ffmpeg` subprocess pipes.
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        let ffmpeg = resolve_tool("ffmpeg").ok_or(MediaError::ToolUnavailable("ffmpeg"))?;
        let probe = Self::probe(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            ffmpeg,
            info: probe.stream,
            has_video: probe.has_video,
            has_audio: probe.has_audio,
            video_pipe: None,
        })
    }

    /// Constructs an adapter from already-probed metadata (useful with mocked decoders/tests).
    #[must_use]
    pub fn new(path: PathBuf, info: MediaStreamInfo) -> Self {
        Self {
            path,
            ffmpeg: PathBuf::new(),
            info,
            has_video: true,
            has_audio: false,
            video_pipe: None,
        }
    }

    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub const fn has_video(&self) -> bool {
        self.has_video
    }

    #[must_use]
    pub const fn has_audio(&self) -> bool {
        self.has_audio
    }

    /// Runs `ffprobe` directly (no shell) and returns raw JSON metadata when installed.
    #[must_use]
    pub fn probe_json(path: &Path) -> Option<String> {
        let output = Command::new(resolve_tool("ffprobe")?)
            .args([
                "-v",
                "quiet",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(path)
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Decodes the entire first audio stream of `self.path` to interleaved `f32` PCM through
    /// the `ffmpeg` subprocess (`-f f32le pipe:1`). Used for timeline audio mixing, metering
    /// and export muxing on every platform (no native codec bindings required).
    pub fn decode_all_audio(&mut self) -> Result<AudioSamples, MediaError> {
        if !self.has_audio {
            return Err(MediaError::DecodeFailed(
                "source has no audio stream".to_owned(),
            ));
        }
        if self.ffmpeg.as_os_str().is_empty() {
            return Err(MediaError::ToolUnavailable("ffmpeg"));
        }
        let rate = self.info.sample_rate_hz.max(1);
        let channels = self.info.channels.max(1);
        let mut child = Command::new(&self.ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(&self.path)
            .args([
                "-map",
                "0:a:0",
                "-f",
                "f32le",
                "-ac",
                &channels.to_string(),
                "-ar",
                &rate.to_string(),
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(MediaError::Io)?;
        let stderr_handle = child.stderr.take().map(|mut stderr| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = stderr.read_to_end(&mut buf);
                String::from_utf8_lossy(&buf).trim().to_owned()
            })
        });
        let mut pcm_bytes = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            match read_bounded(stdout, MAX_DECODE_AUDIO_BYTES) {
                Ok(bytes) => pcm_bytes = bytes,
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(MediaError::Io(err));
                }
            }
        }
        if pcm_bytes.len() > MAX_DECODE_AUDIO_BYTES {
            let _ = child.kill();
            let _ = child.wait();
            return Err(MediaError::LimitExceeded(format!(
                "decoded audio exceeds {MAX_DECODE_AUDIO_BYTES} byte limit"
            )));
        }
        let status = child.wait().map_err(MediaError::Io)?;
        let stderr_text = stderr_handle
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        if !status.success() {
            return Err(MediaError::DecodeFailed(if stderr_text.is_empty() {
                format!("ffmpeg exited with {status}")
            } else {
                stderr_text
            }));
        }
        let samples: Vec<f32> = pcm_bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .map(|s| if s.is_finite() { s } else { 0.0 })
            .collect();
        Ok(AudioSamples {
            sample_rate_hz: rate,
            channels,
            samples,
        })
    }
}

/// Reads at most `limit + 1` bytes from a reader so callers can enforce bounded subprocess output.
pub fn read_bounded<R: Read>(mut reader: R, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    reader
        .by_ref()
        .take(limit.saturating_add(1) as u64)
        .read_to_end(&mut buf)?;
    Ok(buf)
}
