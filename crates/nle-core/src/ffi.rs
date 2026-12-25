//! Explicit `#[repr(C)]` boundary types and safe adapter trait for future native
//! media decode/encode FFI (`ffmpeg`, Media Foundation, etc.).
//! Zero `unsafe` lives in `nle-core`; future foreign calls belong in an isolated adapter crate.

use serde::{Deserialize, Serialize};

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Rgba8 = 0,
    Nv12 = 1,
    P010 = 2,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFrameDesc {
    pub width: u32,
    pub height: u32,
    pub stride_bytes: u32,
    pub pixel_format: u32,
    pub pts_frame: i64,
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
    pub fps: u32,
    pub duration_frames: i64,
    pub sample_rate_hz: u32,
    pub channels: u16,
}

/// Safe abstraction implemented by native FFI decoders or clean-room synthetic decoders.
pub trait MediaDecoder: Send {
    fn stream_info(&self) -> MediaStreamInfo;
    fn decode_video_desc(&mut self, pts_frame: i64) -> Option<VideoFrameDesc>;
    fn decode_audio_desc(&mut self, pts_frame: i64) -> Option<AudioChunkDesc>;
}

/// Deterministic offline decoder for testing frame pipelines without native codec libraries.
#[derive(Debug, Clone)]
pub struct SyntheticFrameDecoder {
    info: MediaStreamInfo,
    pixel_format: PixelFormat,
}

impl SyntheticFrameDecoder {
    #[must_use]
    pub const fn new(info: MediaStreamInfo, pixel_format: PixelFormat) -> Self {
        Self { info, pixel_format }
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
        let bpp = match self.pixel_format {
            PixelFormat::Rgba8 => 4_u32,
            PixelFormat::Nv12 | PixelFormat::P010 => 2_u32,
        };
        Some(VideoFrameDesc {
            width: self.info.width,
            height: self.info.height,
            stride_bytes: self.info.width.saturating_mul(bpp),
            pixel_format: self.pixel_format as u32,
            pts_frame,
        })
    }

    fn decode_audio_desc(&mut self, pts_frame: i64) -> Option<AudioChunkDesc> {
        if pts_frame < 0 || pts_frame >= self.info.duration_frames {
            return None;
        }
        let samples_per_frame = self.info.sample_rate_hz / self.info.fps.max(1);
        Some(AudioChunkDesc {
            sample_rate_hz: self.info.sample_rate_hz,
            channels: self.info.channels,
            reserved: 0,
            frame_count: samples_per_frame,
            pts_frame,
        })
    }
}
