#![allow(unsafe_code)]
//! Windows Media Foundation backend, isolated in one FFI module.
//!
//! * **Decode**: `IMFSourceReader` configured for NV12 output with a D3D11 device manager attached
//!   (the DXVA hardware decode path). If the D3D11 manager cannot be attached the same code falls
//!   back to a software Media Foundation source reader and reports which path was taken.
//! * **Encode**: `IMFSinkWriter` with the `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` attribute set,
//!   accepting NV12 video frames (converted from RGBA in Rust) and 16-bit PCM audio (encoded to
//!   AAC) and writing H.264/HEVC into MP4/MOV.
//! * **Probe**: real container/stream metadata read from the source reader (no ffprobe required).
//!
//! All raw COM calls live here. The public surface only exposes safe Rust types from `nle-core`.

use crate::audio::PcmBuffer;
use crate::color::RgbaImage;
use crate::export::{ExportError, ExportPreset, FrameEncoder};
use crate::ffi::{
    AudioChunkDesc, AudioSamples, ColorInfo, DecodedFrame, MediaDecoder, MediaError, MediaProbe,
    MediaStreamInfo, PixelFormat, RationalFps, VideoFrameDesc,
};
use crate::media_engine::CodecFamily;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dxgi::IDXGIAdapter;
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFActivate, IMFAttributes, IMFDXGIDeviceManager, IMFMediaType, IMFSample,
    IMFSinkWriter, IMFSourceReader, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_PD_DURATION,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SINK_WRITER_DISABLE_THROTTLING,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_AUDIO_STREAM,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFAudioFormat_AAC, MFAudioFormat_Float,
    MFAudioFormat_PCM, MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFCreateSinkWriterFromURL, MFCreateSourceReaderFromURL,
    MFMediaType_Audio, MFMediaType_Video, MFSTARTUP_LITE, MFShutdown, MFStartup,
    MFT_CATEGORY_AUDIO_ENCODER, MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_FRIENDLY_NAME_Attribute, MFTEnumEx, MFVideoFormat_AV1, MFVideoFormat_H264,
    MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoFormat_VP90, MFVideoInterlace_Progressive,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantToUInt64,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Variant::VT_I8;
use windows::core::{GUID, HSTRING, Interface, PWSTR};

const REFERENCE_TIME_PER_SECOND: i64 = 10_000_000;
const MAX_DECODE_AUDIO_SAMPLES: usize = 64 * 1024 * 1024;
const MAX_SEEK_DISCARD_SAMPLES: usize = 20_000;

/// Hardware-accelerated codec MFTs registered on this machine (enumerated via `MFTEnumEx`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodecInventory {
    pub hardware_video_decoders: Vec<String>,
    pub hardware_video_encoders: Vec<String>,
    pub hardware_audio_encoders: Vec<String>,
}

/// Ensures Media Foundation is started process-wide and COM is initialized on the calling thread.
fn mf_ready() -> Result<(), String> {
    static MF: OnceLock<Result<(), String>> = OnceLock::new();
    let started = MF.get_or_init(|| unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE).map_err(|e| format!("MFStartup failed: {e}"))
    });
    started.clone()?;
    thread_local! {
        static COM_READY: Cell<bool> = const { Cell::new(false) };
    }
    COM_READY.with(|ready| {
        if !ready.get() {
            // An existing apartment mode (e.g. STA UI thread) is fine for Media Foundation.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            ready.set(true);
        }
    });
    Ok(())
}

/// Stops Media Foundation for the calling thread/process (intended for diagnostics/tests).
pub fn shutdown() {
    unsafe {
        let _ = MFShutdown();
    }
}

#[must_use]
pub fn backend_available() -> bool {
    mf_ready().is_ok()
}

fn map_hresult(context: &str, err: windows::core::Error) -> String {
    format!("{context}: {err}")
}

unsafe fn enumerate_hardware_category(category: GUID) -> Vec<String> {
    let mut raw: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0_u32;
    let flags = MFT_ENUM_FLAG(MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
    let hr = unsafe { MFTEnumEx(category, flags, None, None, &mut raw, &mut count) };
    if hr.is_err() || raw.is_null() {
        return Vec::new();
    }
    let mut names = Vec::new();
    for idx in 0..count as usize {
        // Takes ownership of the reference returned by MFTEnumEx; released on drop.
        let Some(activate) = (unsafe { (*raw.add(idx)).take() }) else {
            continue;
        };
        let mut name_ptr = PWSTR::null();
        let mut len = 0_u32;
        let got = unsafe {
            activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut name_ptr, &mut len)
        };
        if got.is_ok() && !name_ptr.0.is_null() {
            let slice = unsafe { std::slice::from_raw_parts(name_ptr.0, len as usize) };
            let text: String = String::from_utf16_lossy(slice)
                .trim_end_matches('\0')
                .to_owned();
            if !text.is_empty() {
                names.push(text);
            }
            unsafe { CoTaskMemFree(Some(name_ptr.0.cast())) };
        }
    }
    unsafe { CoTaskMemFree(Some(raw.cast())) };
    names
}

/// Enumerates registered hardware Media Foundation transforms (video decoders, video encoders,
/// audio encoders). Useful as a capability check and for reporting in benchmarks.
#[must_use]
pub fn hardware_inventory() -> CodecInventory {
    if mf_ready().is_err() {
        return CodecInventory::default();
    }
    CodecInventory {
        hardware_video_decoders: unsafe { enumerate_hardware_category(MFT_CATEGORY_VIDEO_DECODER) },
        hardware_video_encoders: unsafe { enumerate_hardware_category(MFT_CATEGORY_VIDEO_ENCODER) },
        hardware_audio_encoders: unsafe { enumerate_hardware_category(MFT_CATEGORY_AUDIO_ENCODER) },
    }
}

fn fourcc_from_guid(guid: &GUID) -> Option<String> {
    // Media subtype GUIDs are 0xXXXXXXXX-0000-0010-8000-00AA00389B71 with a FourCC in Data1.
    let base = GUID::from_u128(0x0000_0000_0000_0010_8000_00aa_0038_9b71);
    let mut probe = *guid;
    probe.data1 = 0;
    if probe != base {
        return None;
    }
    let bytes = guid.data1.to_le_bytes();
    if bytes.iter().all(|b| b.is_ascii_graphic()) {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else {
        None
    }
}

fn video_subtype_name(guid: &GUID) -> String {
    if *guid == MFVideoFormat_H264 {
        "H.264".to_owned()
    } else if *guid == MFVideoFormat_HEVC {
        "HEVC".to_owned()
    } else if *guid == MFVideoFormat_AV1 {
        "AV1".to_owned()
    } else if *guid == MFVideoFormat_VP90 {
        "VP9".to_owned()
    } else {
        fourcc_from_guid(guid).unwrap_or_else(|| "unknown".to_owned())
    }
}

fn audio_subtype_name(guid: &GUID) -> String {
    if *guid == MFAudioFormat_AAC {
        "AAC".to_owned()
    } else if *guid == MFAudioFormat_PCM {
        "PCM".to_owned()
    } else if *guid == MFAudioFormat_Float {
        "PCM float".to_owned()
    } else {
        fourcc_from_guid(guid).unwrap_or_else(|| "unknown".to_owned())
    }
}

unsafe fn create_dxgi_manager() -> Result<(ID3D11Device, IMFDXGIDeviceManager), String> {
    let mut device: Option<ID3D11Device> = None;
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            windows::Win32::Foundation::HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    }
    .map_err(|e| map_hresult("D3D11CreateDevice", e))?;
    let device = device.ok_or_else(|| "D3D11CreateDevice returned no device".to_owned())?;
    let mut token = 0_u32;
    let mut manager: Option<IMFDXGIDeviceManager> = None;
    unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }
        .map_err(|e| map_hresult("MFCreateDXGIDeviceManager", e))?;
    let manager =
        manager.ok_or_else(|| "MFCreateDXGIDeviceManager returned no manager".to_owned())?;
    unsafe { manager.ResetDevice(&device, token) }
        .map_err(|e| map_hresult("IMFDXGIDeviceManager::ResetDevice", e))?;
    Ok((device, manager))
}

fn propvariant_i64(value: i64) -> PROPVARIANT {
    let inner = PROPVARIANT_0_0 {
        vt: VT_I8,
        wReserved1: 0,
        wReserved2: 0,
        wReserved3: 0,
        Anonymous: PROPVARIANT_0_0_0 { hVal: value },
    };
    PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(inner),
        },
    }
}

fn packed_u64(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

fn unpack_high(value: u64) -> u32 {
    (value >> 32) as u32
}

fn unpack_low(value: u64) -> u32 {
    (value & 0xFFFF_FFFF) as u32
}

/// A real Media Foundation decoder for one media file (video + optional audio).
pub struct WmfDecoder {
    reader: IMFSourceReader,
    path: PathBuf,
    info: MediaStreamInfo,
    video_stream: Option<u32>,
    audio_stream: Option<u32>,
    video_codec: String,
    audio_codec: Option<String>,
    pixel_format_name: String,
    video_stride: u32,
    video_coded_height: u32,
    audio_bits: u32,
    audio_is_float: bool,
    hardware_path: bool,
    last_frame: Option<(i64, DecodedFrame)>,
    audio_cache: Option<AudioSamples>,
}

impl fmt::Debug for WmfDecoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WmfDecoder")
            .field("path", &self.path)
            .field("video_stream", &self.video_stream)
            .field("audio_stream", &self.audio_stream)
            .field("hardware_path", &self.hardware_path)
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

// SAFETY: Media Foundation COM objects are agile/free-threaded when created in an MTA; the decoder
// is only ever used by one thread at a time (it is moved between worker threads, never shared).
unsafe impl Send for WmfDecoder {}

impl WmfDecoder {
    /// Opens `path` for decode, preferring the hardware (D3D11 device manager) path.
    pub fn open(path: &Path) -> Result<Self, MediaError> {
        mf_ready().map_err(MediaError::DecodeFailed)?;
        match Self::open_with_mode(path, true) {
            Ok(decoder) => Ok(decoder),
            Err(hw_err) => Self::open_with_mode(path, false).map_err(|sw_err| {
                MediaError::DecodeFailed(format!(
                    "hardware path failed ({hw_err}); software path failed ({sw_err})"
                ))
            }),
        }
    }

    fn open_with_mode(path: &Path, try_hardware: bool) -> Result<Self, String> {
        let url = HSTRING::from(path.to_string_lossy().as_ref());
        let mut attrs_out: Option<IMFAttributes> = None;
        unsafe { MFCreateAttributes(&mut attrs_out, 4) }
            .map_err(|e| map_hresult("MFCreateAttributes", e))?;
        let attrs = attrs_out.ok_or_else(|| "MFCreateAttributes returned nothing".to_owned())?;
        unsafe {
            attrs
                .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
                .map_err(|e| map_hresult("enable video processing", e))?;
            let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1);
        }
        let mut hardware_path = false;
        if try_hardware {
            match unsafe { create_dxgi_manager() } {
                Ok((_device, manager)) => {
                    let attached =
                        unsafe { attrs.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager) };
                    hardware_path = attached.is_ok();
                }
                Err(_) => hardware_path = false,
            }
        }
        let reader = match unsafe { MFCreateSourceReaderFromURL(&url, None::<&IMFAttributes>) } {
            Ok(reader) => reader,
            Err(_) => unsafe { MFCreateSourceReaderFromURL(&url, &attrs) }
                .map_err(|e| map_hresult("MFCreateSourceReaderFromURL", e))?,
        };

        let first_video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let first_audio = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

        // Native subtypes first, so we can report real codec names.
        let native_video = unsafe { reader.GetNativeMediaType(first_video, 0) }.ok();
        let native_video_subtype = native_video
            .as_ref()
            .and_then(|t| unsafe { t.GetGUID(&MF_MT_SUBTYPE) }.ok());
        let native_audio = unsafe { reader.GetNativeMediaType(first_audio, 0) }.ok();
        let native_audio_subtype = native_audio
            .as_ref()
            .and_then(|t| unsafe { t.GetGUID(&MF_MT_SUBTYPE) }.ok());

        // Video: request NV12 at the native frame size.
        let mut video_stream = None;
        let mut width = 0_u32;
        let mut height = 0_u32;
        let mut video_stride = 0_u32;
        let mut video_coded_height = 0_u32;
        let mut fps = RationalFps { num: 24, den: 1 };
        let mut pixel_format_name = String::new();
        if let Ok(video_out) = unsafe { MFCreateMediaType() } {
            let configured = (|| -> Result<(), String> {
                unsafe {
                    video_out
                        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                        .map_err(|e| map_hresult("video major type", e))?;
                    video_out
                        .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
                        .map_err(|e| map_hresult("video subtype", e))?;
                    reader
                        .SetCurrentMediaType(first_video, None, &video_out)
                        .map_err(|e| map_hresult("SetCurrentMediaType(video)", e))?;
                }
                drop(
                    unsafe { reader.GetCurrentMediaType(first_video) }
                        .map_err(|e| map_hresult("GetCurrentMediaType(video)", e))?,
                );
                Ok(())
            })();
            if configured.is_ok()
                && let Ok(current) = unsafe { reader.GetCurrentMediaType(first_video) }
            {
                let size = unsafe { current.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(0);
                let rate = unsafe { current.GetUINT64(&MF_MT_FRAME_RATE) }.unwrap_or(0);
                let candidate_w = unpack_high(size);
                let candidate_h = unpack_low(size);
                let candidate_fps = RationalFps {
                    num: unpack_high(rate),
                    den: unpack_low(rate),
                };
                if candidate_w > 0
                    && candidate_h > 0
                    && candidate_fps.num > 0
                    && candidate_fps.den > 0
                {
                    let (vis_w, vis_h) =
                        read_visible_dimensions(&current, candidate_w, candidate_h);
                    width = vis_w;
                    height = vis_h;
                    video_coded_height = candidate_h;
                    fps = candidate_fps;
                    video_stride = unsafe { current.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
                        .map(|s| (s as i32).unsigned_abs())
                        .unwrap_or(candidate_w)
                        .max(candidate_w);
                    video_stream = Some(first_video);
                    pixel_format_name = "NV12".to_owned();
                }
            }
        }

        // Audio: request 16-bit PCM at the native sample rate/channel count.
        let mut audio_stream = None;
        let mut sample_rate_hz = 0_u32;
        let mut channels = 0_u16;
        let mut audio_bits = 16_u32;
        let mut audio_is_float = false;
        if let Ok(audio_out) = unsafe { MFCreateMediaType() } {
            let configured = (|| -> Result<(), String> {
                unsafe {
                    audio_out
                        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                        .map_err(|e| map_hresult("audio major type", e))?;
                    audio_out
                        .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                        .map_err(|e| map_hresult("audio subtype", e))?;
                    reader
                        .SetCurrentMediaType(first_audio, None, &audio_out)
                        .map_err(|e| map_hresult("SetCurrentMediaType(audio)", e))?;
                }
                Ok(())
            })();
            if configured.is_ok()
                && let Ok(current) = unsafe { reader.GetCurrentMediaType(first_audio) }
            {
                let rate =
                    unsafe { current.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }.unwrap_or(0);
                let ch = unsafe { current.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }.unwrap_or(0);
                let bits = unsafe { current.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE) }.unwrap_or(16);
                let subtype =
                    unsafe { current.GetGUID(&MF_MT_SUBTYPE) }.unwrap_or(MFAudioFormat_PCM);
                if rate > 0 && ch > 0 && ch <= 32 {
                    sample_rate_hz = rate;
                    channels = ch as u16;
                    audio_bits = bits;
                    audio_is_float = subtype == MFAudioFormat_Float;
                    audio_stream = Some(first_audio);
                }
            }
        }

        if video_stream.is_none() && audio_stream.is_none() {
            return Err("no decodable video or audio stream".to_owned());
        }

        // `MF_PD_DURATION` is a presentation-level attribute, so it must be queried
        // against `MF_SOURCE_READER_MEDIASOURCE` (`0xFFFF_FFFF`), not a stream index.
        const MF_SOURCE_READER_MEDIASOURCE_INDEX: u32 = 0xFFFF_FFFF;
        let mut duration_frames = 0_i64;
        if let Ok(pv) = unsafe {
            reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE_INDEX, &MF_PD_DURATION)
        } {
            if let Ok(ticks) = unsafe { PropVariantToUInt64(&pv) } {
                let fps_f = fps.as_f64().max(1.0);
                let frames = (ticks as f64 / REFERENCE_TIME_PER_SECOND as f64 * fps_f).round();
                if frames.is_finite() && frames > 0.0 {
                    duration_frames = frames.min(i64::MAX as f64) as i64;
                }
            }
        }

        let video_codec = native_video_subtype
            .as_ref()
            .map(video_subtype_name)
            .unwrap_or_else(|| "none".to_owned());
        let audio_codec = native_audio_subtype.as_ref().map(audio_subtype_name);
        let info = MediaStreamInfo {
            width,
            height,
            fps,
            duration_frames,
            sample_rate_hz,
            channels,
            primaries: crate::ffi::ColorPrimaries::Bt709,
            transfer: crate::ffi::TransferCharacteristics::Bt709,
            matrix: crate::ffi::MatrixCoefficients::Bt709,
            range: crate::ffi::ColorRange::Limited,
        };

        Ok(Self {
            reader,
            path: path.to_path_buf(),
            info,
            video_stream,
            audio_stream,
            video_codec,
            audio_codec,
            pixel_format_name,
            video_stride,
            video_coded_height,
            audio_bits,
            audio_is_float,
            hardware_path: hardware_path && video_stream.is_some(),
            last_frame: None,
            audio_cache: None,
        })
    }

    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.path
    }

    /// True when the D3D11 device manager was attached (DXVA hardware decode path).
    #[must_use]
    pub const fn hardware_path(&self) -> bool {
        self.hardware_path
    }

    #[must_use]
    pub const fn has_video(&self) -> bool {
        self.video_stream.is_some()
    }

    #[must_use]
    pub const fn has_audio(&self) -> bool {
        self.audio_stream.is_some()
    }

    #[must_use]
    pub fn video_codec(&self) -> &str {
        &self.video_codec
    }

    /// Builds a `MediaProbe` from real stream metadata read by Media Foundation.
    #[must_use]
    pub fn probe(&self) -> MediaProbe {
        let ext = self
            .path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        MediaProbe {
            stream: self.info.clone(),
            video_codec: if self.has_video() {
                self.video_codec.clone()
            } else {
                String::new()
            },
            video_profile: None,
            pixel_format: self.pixel_format_name.clone(),
            audio_codec: self.audio_codec.clone(),
            format_name: ext,
            has_video: self.has_video(),
            has_audio: self.has_audio(),
        }
    }

    fn frame_duration_100ns(&self) -> i64 {
        let num = i128::from(self.info.fps.num.max(1));
        let den = i128::from(self.info.fps.den.max(1));
        ((den * i128::from(REFERENCE_TIME_PER_SECOND)) / num).max(1) as i64
    }

    fn pts_to_100ns(&self, pts_frame: i64) -> i64 {
        let ticks = i128::from(pts_frame) * i128::from(self.frame_duration_100ns());
        ticks.clamp(0, i128::from(i64::MAX)) as i64
    }

    fn time_to_pts(&self, ticks: i64) -> i64 {
        let frame_dur = i128::from(self.frame_duration_100ns());
        if frame_dur <= 0 {
            return 0;
        }
        // Round to the nearest frame to absorb 100 ns rounding in the container.
        ((i128::from(ticks) + frame_dur / 2) / frame_dur) as i64
    }

    fn seek(&mut self, pts_frame: i64) -> Result<(), String> {
        let target = propvariant_i64(self.pts_to_100ns(pts_frame));
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &target) }
            .map_err(|e| map_hresult("SetCurrentPosition", e))?;
        self.last_frame = None;
        Ok(())
    }

    /// Re-reads frame size, visible display aperture, stride, and fps after a format change.
    fn refresh_video_format(&mut self, stream: u32) {
        // SAFETY: `self.reader` is a live Media Foundation source reader created on this decoder.
        if let Ok(current) = unsafe { self.reader.GetCurrentMediaType(stream) } {
            let size = unsafe { current.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(0);
            let rate = unsafe { current.GetUINT64(&MF_MT_FRAME_RATE) }.unwrap_or(0);
            let coded_w = unpack_high(size);
            let coded_h = unpack_low(size);
            if coded_w > 0 && coded_h > 0 {
                let (vis_w, vis_h) = read_visible_dimensions(&current, coded_w, coded_h);
                self.info.width = vis_w;
                self.info.height = vis_h;
                self.video_coded_height = coded_h;
                self.video_stride = unsafe { current.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
                    .map(|s| (s as i32).unsigned_abs())
                    .unwrap_or(coded_w)
                    .max(coded_w);
            }
            let num = unpack_high(rate);
            let den = unpack_low(rate);
            if num > 0 && den > 0 {
                self.info.fps = RationalFps { num, den };
            }
        }
    }

    /// Reads the next video sample at or after `wanted_pts`, copying it into a tightly packed NV12 frame.
    fn read_video_sample(&mut self, wanted_pts: i64) -> Option<DecodedFrame> {
        let stream = self.video_stream?;
        for _ in 0..MAX_SEEK_DISCARD_SAMPLES {
            let mut actual_stream = 0_u32;
            let mut flags = 0_u32;
            let mut timestamp = 0_i64;
            let mut sample: Option<IMFSample> = None;
            let read = unsafe {
                self.reader.ReadSample(
                    stream,
                    0,
                    Some(&mut actual_stream),
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
            };
            if read.is_err() {
                return None;
            }
            if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32) != 0 {
                self.refresh_video_format(stream);
            }
            let Some(sample) = sample else {
                if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                    return None;
                }
                continue;
            };
            let pts = self.time_to_pts(timestamp);
            if pts < wanted_pts {
                continue;
            }
            let width = self.info.width as usize;
            let height = self.info.height as usize;
            let coded_h = (self.video_coded_height as usize).max(height);
            let desc = VideoFrameDesc::build(
                self.info.width,
                self.info.height,
                PixelFormat::Nv12,
                pts,
                ColorInfo {
                    primaries: self.info.primaries,
                    transfer: self.info.transfer,
                    matrix: self.info.matrix,
                    range: self.info.range,
                },
            );

            // Fast, exact path for D3D11/DXVA surfaces: Lock2D gives the real hardware row pitch.
            let data = copy_nv12_from_sample_2d(&sample, width, height, coded_h).or_else(|| {
                copy_nv12_from_contiguous_sample(
                    &sample,
                    width,
                    height,
                    coded_h,
                    self.video_stride as usize,
                )
            })?;
            return Some(DecodedFrame { desc, data });
        }
        None
    }

    /// Decodes the full audio track once through the same Media Foundation source reader.
    pub fn decode_all_audio(&mut self) -> Result<AudioSamples, MediaError> {
        if let Some(cached) = &self.audio_cache {
            return Ok(cached.clone());
        }
        let stream = self
            .audio_stream
            .ok_or_else(|| MediaError::DecodeFailed("media has no audio stream".to_owned()))?;
        let channels = usize::from(self.info.channels.max(1));
        let bytes_per_sample = (self.audio_bits / 8).max(1) as usize;
        let mut samples: Vec<f32> = Vec::new();
        loop {
            let mut actual_stream = 0_u32;
            let mut flags = 0_u32;
            let mut timestamp = 0_i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                self.reader.ReadSample(
                    stream,
                    0,
                    Some(&mut actual_stream),
                    Some(&mut flags),
                    Some(&mut timestamp),
                    Some(&mut sample),
                )
            }
            .map_err(|e| MediaError::DecodeFailed(map_hresult("ReadSample(audio)", e)))?;
            if let Some(sample) = sample {
                let buffer = unsafe { sample.ConvertToContiguousBuffer() }.map_err(|e| {
                    MediaError::DecodeFailed(map_hresult("ConvertToContiguousBuffer", e))
                })?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut length = 0_u32;
                unsafe { buffer.Lock(&mut ptr, None, Some(&mut length)) }.map_err(|e| {
                    MediaError::DecodeFailed(map_hresult("IMFMediaBuffer::Lock", e))
                })?;
                let raw = if ptr.is_null() || length == 0 {
                    Vec::new()
                } else {
                    unsafe { std::slice::from_raw_parts(ptr, length as usize).to_vec() }
                };
                let _ = unsafe { buffer.Unlock() };
                for chunk in raw.chunks_exact(bytes_per_sample) {
                    let value = match (self.audio_is_float, self.audio_bits) {
                        (true, 32) => f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
                        (false, 16) => {
                            f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32_768.0
                        }
                        (false, 24) => {
                            let v = i32::from_le_bytes([0, chunk[0], chunk[1], chunk[2]]) >> 8;
                            v as f32 / 8_388_608.0
                        }
                        (false, 32) => {
                            i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32
                                / 2_147_483_648.0
                        }
                        _ => 0.0,
                    };
                    samples.push(if value.is_finite() { value } else { 0.0 });
                }
                if samples.len() > MAX_DECODE_AUDIO_SAMPLES {
                    return Err(MediaError::LimitExceeded(format!(
                        "decoded audio exceeds {MAX_DECODE_AUDIO_SAMPLES} samples"
                    )));
                }
            }
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                break;
            }
        }
        // Trim any partial frame at the tail so interleaved data stays aligned.
        let aligned = samples.len() - (samples.len() % channels);
        samples.truncate(aligned);
        let decoded = AudioSamples {
            sample_rate_hz: self.info.sample_rate_hz,
            channels: self.info.channels,
            samples,
        };
        self.audio_cache = Some(decoded.clone());
        Ok(decoded)
    }

    fn samples_per_video_frame(&self) -> usize {
        let fps = self.info.fps.as_f64().max(1.0);
        ((f64::from(self.info.sample_rate_hz) / fps).round() as usize).max(1)
    }
}

impl MediaDecoder for WmfDecoder {
    fn stream_info(&self) -> MediaStreamInfo {
        self.info.clone()
    }

    fn decode_video_desc(&mut self, pts_frame: i64) -> Option<VideoFrameDesc> {
        if self.video_stream.is_none()
            || pts_frame < 0
            || (self.info.duration_frames > 0 && pts_frame >= self.info.duration_frames)
        {
            return None;
        }
        Some(VideoFrameDesc::build(
            self.info.width,
            self.info.height,
            PixelFormat::Nv12,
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
        if self.video_stream.is_none() || pts_frame < 0 {
            return None;
        }
        if let Some((cached_pts, frame)) = &self.last_frame
            && *cached_pts == pts_frame
        {
            return Some(frame.clone());
        }
        let sequential = self
            .last_frame
            .as_ref()
            .is_some_and(|(cached_pts, _)| *cached_pts + 1 == pts_frame);
        if !sequential && self.seek(pts_frame).is_err() {
            return None;
        }
        let frame = self.read_video_sample(pts_frame)?;
        self.last_frame = Some((pts_frame, frame.clone()));
        Some(frame)
    }

    fn decode_audio_desc(&mut self, pts_frame: i64) -> Option<AudioChunkDesc> {
        if self.audio_stream.is_none() || pts_frame < 0 || self.info.sample_rate_hz == 0 {
            return None;
        }
        Some(AudioChunkDesc {
            sample_rate_hz: self.info.sample_rate_hz,
            channels: self.info.channels,
            reserved: 0,
            frame_count: self.samples_per_video_frame() as u32,
            pts_frame,
        })
    }

    fn decode_audio_samples(&mut self, pts_frame: i64) -> Option<AudioSamples> {
        if self.audio_stream.is_none() || pts_frame < 0 {
            return None;
        }
        let all = self.decode_all_audio().ok()?;
        let channels = usize::from(all.channels.max(1));
        let start = (pts_frame as usize)
            .checked_mul(self.samples_per_video_frame())?
            .checked_mul(channels)?;
        if start >= all.samples.len() {
            return None;
        }
        let want = self.samples_per_video_frame().saturating_mul(channels);
        let end = start.saturating_add(want).min(all.samples.len());
        Some(AudioSamples {
            sample_rate_hz: all.sample_rate_hz,
            channels: all.channels,
            samples: all.samples[start..end].to_vec(),
        })
    }
}

/// Opens a file with Media Foundation and tests whether it can be decoded.
pub fn probe_file(path: &Path) -> Result<MediaProbe, MediaError> {
    let decoder = WmfDecoder::open(path)?;
    Ok(decoder.probe())
}

/// Decodes the complete audio track of any container supported by Media Foundation into a PCM buffer.
pub fn decode_file_audio(path: &Path) -> Option<PcmBuffer> {
    if !path.is_file() {
        return None;
    }
    let mut path_decoder = WmfDecoder::open(path).ok()?;
    if !path_decoder.has_audio() {
        return None;
    }
    let decoded = path_decoder.decode_all_audio().ok()?;
    if decoded.samples.is_empty() {
        return None;
    }
    Some(PcmBuffer {
        sample_rate: decoded.sample_rate_hz,
        channels: decoded.channels,
        samples: decoded.samples,
    })
}

/// Converts a tightly packed RGBA8 image into NV12 (BT.709 limited range) for hardware encoders.
#[must_use]
pub fn rgba_to_nv12(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let y_size = w.saturating_mul(h);
    let chroma_h = h.div_ceil(2);
    let uv_size = w.saturating_mul(chroma_h);
    let mut out = vec![0_u8; y_size + uv_size];
    if w == 0 || h == 0 || rgba.len() < w.saturating_mul(h).saturating_mul(4) {
        return out;
    }
    const Y_R: f32 = 0.2126 * (219.0 / 255.0);
    const Y_G: f32 = 0.7152 * (219.0 / 255.0);
    const Y_B: f32 = 0.0722 * (219.0 / 255.0);
    const CB_SCALE: f32 = 224.0 / 255.0 / (2.0 * (1.0 - 0.0722));
    const CR_SCALE: f32 = 224.0 / 255.0 / (2.0 * (1.0 - 0.2126));

    for y in 0..h {
        let row = y * w * 4;
        let y_row = y * w;
        for x in 0..w {
            let p = row + x * 4;
            let r = f32::from(rgba[p]);
            let g = f32::from(rgba[p + 1]);
            let b = f32::from(rgba[p + 2]);
            let luma = 16.0 + Y_R * r + Y_G * g + Y_B * b;
            out[y_row + x] = luma.round().clamp(0.0, 255.0) as u8;
        }
    }
    let uv_base = y_size;
    for cy in 0..chroma_h {
        let y0 = cy * 2;
        let y1 = (y0 + 1).min(h - 1);
        let uv_row = uv_base + cy * w;
        for cx in 0..(w / 2) {
            let x0 = cx * 2;
            let x1 = (x0 + 1).min(w - 1);
            let mut sum = [0.0_f32; 3];
            for (py, px) in [(y0, x0), (y0, x1), (y1, x0), (y1, x1)] {
                let p = (py * w + px) * 4;
                sum[0] += f32::from(rgba[p]);
                sum[1] += f32::from(rgba[p + 1]);
                sum[2] += f32::from(rgba[p + 2]);
            }
            let r = sum[0] * 0.25;
            let g = sum[1] * 0.25;
            let b = sum[2] * 0.25;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let cb = 128.0 + (b - luma) * CB_SCALE;
            let cr = 128.0 + (r - luma) * CR_SCALE;
            out[uv_row + cx * 2] = cb.round().clamp(0.0, 255.0) as u8;
            out[uv_row + cx * 2 + 1] = cr.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn make_sample(bytes: &[u8]) -> Result<IMFSample, ExportError> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| ExportError::Encoder("sample exceeds 4 GiB".to_owned()))?;
    let buffer = unsafe { MFCreateMemoryBuffer(len) }
        .map_err(|e| ExportError::Encoder(map_hresult("MFCreateMemoryBuffer", e)))?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    unsafe { buffer.Lock(&mut ptr, None, None) }
        .map_err(|e| ExportError::Encoder(map_hresult("IMFMediaBuffer::Lock", e)))?;
    if !ptr.is_null() && !bytes.is_empty() {
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len()) };
    }
    let _ = unsafe { buffer.Unlock() };
    let _ = unsafe { buffer.SetCurrentLength(len) };
    let sample = unsafe { MFCreateSample() }
        .map_err(|e| ExportError::Encoder(map_hresult("MFCreateSample", e)))?;
    unsafe { sample.AddBuffer(&buffer) }
        .map_err(|e| ExportError::Encoder(map_hresult("IMFSample::AddBuffer", e)))?;
    Ok(sample)
}

unsafe fn configure_type(
    media_type: &IMFMediaType,
    entries: &[(&GUID, TypeValue)],
) -> Result<(), String> {
    for (key, value) in entries {
        let result = unsafe {
            match value {
                TypeValue::Guid(guid) => media_type.SetGUID(*key, guid),
                TypeValue::U32(v) => media_type.SetUINT32(*key, *v),
                TypeValue::U64(v) => media_type.SetUINT64(*key, *v),
            }
        };
        result.map_err(|e| map_hresult("IMFMediaType::Set*", e))?;
    }
    Ok(())
}

enum TypeValue {
    Guid(GUID),
    U32(u32),
    U64(u64),
}

struct AudioTrackState {
    pcm: PcmBuffer,
    cursor: usize,
    channels: usize,
    rate: u32,
}

/// Real Media Foundation encoder: H.264 or HEVC video + optional AAC audio via `IMFSinkWriter`.
pub struct WmfEncoder {
    writer: IMFSinkWriter,
    output: PathBuf,
    width: u32,
    height: u32,
    fps: u32,
    frame_duration: i64,
    video_stream: u32,
    audio_stream: Option<u32>,
    audio: Option<AudioTrackState>,
    frames_written: u64,
    finished: bool,
    hardware_requested: bool,
}

impl fmt::Debug for WmfEncoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WmfEncoder")
            .field("output", &self.output)
            .field("dimensions", &(self.width, self.height))
            .field("fps", &self.fps)
            .field("frames_written", &self.frames_written)
            .field("hardware_requested", &self.hardware_requested)
            .finish_non_exhaustive()
    }
}

impl WmfEncoder {
    /// Creates a SinkWriter for `output`. `audio` is an optional timeline mix plus the first sample
    /// frame to encode (so the exported audio starts at the job's `start_frame`).
    pub fn new(
        output: &Path,
        preset: &ExportPreset,
        audio: Option<(PcmBuffer, usize)>,
    ) -> Result<Self, ExportError> {
        preset.validate()?;
        mf_ready().map_err(ExportError::Encoder)?;
        if !matches!(
            preset.container,
            crate::media_engine::ContainerFormat::Mp4 | crate::media_engine::ContainerFormat::Mov
        ) {
            return Err(ExportError::Encoder(
                "Media Foundation encoder writes MP4/MOV containers only".to_owned(),
            ));
        }
        let video_subtype = match preset.codec {
            CodecFamily::H264 => MFVideoFormat_H264,
            CodecFamily::Hevc => MFVideoFormat_HEVC,
            other => {
                return Err(ExportError::Encoder(format!(
                    "Media Foundation hardware encoder supports H.264/HEVC, not {other:?}"
                )));
            }
        };
        if let Some(parent) = output.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| ExportError::Io(e.to_string()))?;
        }
        if output.exists() {
            let _ = std::fs::remove_file(output);
        }

        let mut attrs_out: Option<IMFAttributes> = None;
        unsafe { MFCreateAttributes(&mut attrs_out, 4) }
            .map_err(|e| ExportError::Encoder(map_hresult("MFCreateAttributes", e)))?;
        let attrs = attrs_out.ok_or_else(|| {
            ExportError::Encoder("MFCreateAttributes returned no attributes".to_owned())
        })?;
        unsafe {
            attrs
                .SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)
                .map_err(|e| ExportError::Encoder(map_hresult("enable hardware transforms", e)))?;
            let _ = attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1);
        }
        let url = HSTRING::from(output.to_string_lossy().as_ref());
        let writer = unsafe {
            MFCreateSinkWriterFromURL(
                &url,
                None::<&windows::Win32::Media::MediaFoundation::IMFByteStream>,
                &attrs,
            )
        }
        .map_err(|e| ExportError::Encoder(map_hresult("MFCreateSinkWriterFromURL", e)))?;

        let fps = preset.fps.max(1);
        // Output video type.
        let out_video = unsafe { MFCreateMediaType() }
            .map_err(|e| ExportError::Encoder(map_hresult("MFCreateMediaType", e)))?;
        unsafe {
            configure_type(
                &out_video,
                &[
                    (&MF_MT_MAJOR_TYPE, TypeValue::Guid(MFMediaType_Video)),
                    (&MF_MT_SUBTYPE, TypeValue::Guid(video_subtype)),
                    (
                        &MF_MT_AVG_BITRATE,
                        TypeValue::U32(preset.video_bitrate_kbps.saturating_mul(1000)),
                    ),
                    (
                        &MF_MT_FRAME_SIZE,
                        TypeValue::U64(packed_u64(preset.width, preset.height)),
                    ),
                    (&MF_MT_FRAME_RATE, TypeValue::U64(packed_u64(fps, 1))),
                    (
                        &MF_MT_INTERLACE_MODE,
                        TypeValue::U32(MFVideoInterlace_Progressive.0 as u32),
                    ),
                    (&MF_MT_PIXEL_ASPECT_RATIO, TypeValue::U64(packed_u64(1, 1))),
                ],
            )
        }
        .map_err(ExportError::Encoder)?;
        let video_stream = unsafe { writer.AddStream(&out_video) }
            .map_err(|e| ExportError::Encoder(map_hresult("IMFSinkWriter::AddStream(video)", e)))?;

        // Input video type: NV12 (top-down), width stride.
        let in_video = unsafe { MFCreateMediaType() }
            .map_err(|e| ExportError::Encoder(map_hresult("MFCreateMediaType", e)))?;
        unsafe {
            configure_type(
                &in_video,
                &[
                    (&MF_MT_MAJOR_TYPE, TypeValue::Guid(MFMediaType_Video)),
                    (&MF_MT_SUBTYPE, TypeValue::Guid(MFVideoFormat_NV12)),
                    (
                        &MF_MT_FRAME_SIZE,
                        TypeValue::U64(packed_u64(preset.width, preset.height)),
                    ),
                    (&MF_MT_FRAME_RATE, TypeValue::U64(packed_u64(fps, 1))),
                    (
                        &MF_MT_INTERLACE_MODE,
                        TypeValue::U32(MFVideoInterlace_Progressive.0 as u32),
                    ),
                    (&MF_MT_PIXEL_ASPECT_RATIO, TypeValue::U64(packed_u64(1, 1))),
                    (&MF_MT_DEFAULT_STRIDE, TypeValue::U32(preset.width)),
                ],
            )
        }
        .map_err(ExportError::Encoder)?;
        unsafe { writer.SetInputMediaType(video_stream, &in_video, None::<&IMFAttributes>) }
            .map_err(|e| {
                ExportError::Encoder(map_hresult("IMFSinkWriter::SetInputMediaType(video)", e))
            })?;

        // Optional AAC audio stream.
        let mut audio_stream = None;
        let mut audio_state = None;
        if let Some((pcm, start_sample)) = audio {
            let channels = preset.channels.max(1);
            let rate = preset.sample_rate.max(1);
            let conformed = pcm.conform(rate, channels);
            if !conformed.samples.is_empty() {
                let out_audio = unsafe { MFCreateMediaType() }
                    .map_err(|e| ExportError::Encoder(map_hresult("MFCreateMediaType", e)))?;
                let avg_bytes = 12_000_u32.saturating_mul(u32::from(channels));
                unsafe {
                    configure_type(
                        &out_audio,
                        &[
                            (&MF_MT_MAJOR_TYPE, TypeValue::Guid(MFMediaType_Audio)),
                            (&MF_MT_SUBTYPE, TypeValue::Guid(MFAudioFormat_AAC)),
                            (&MF_MT_AUDIO_BITS_PER_SAMPLE, TypeValue::U32(16)),
                            (&MF_MT_AUDIO_SAMPLES_PER_SECOND, TypeValue::U32(rate)),
                            (
                                &MF_MT_AUDIO_NUM_CHANNELS,
                                TypeValue::U32(u32::from(channels)),
                            ),
                            (&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, TypeValue::U32(avg_bytes)),
                        ],
                    )
                }
                .map_err(ExportError::Encoder)?;
                let stream = unsafe { writer.AddStream(&out_audio) }.map_err(|e| {
                    ExportError::Encoder(map_hresult("IMFSinkWriter::AddStream(audio)", e))
                })?;
                let in_audio = unsafe { MFCreateMediaType() }
                    .map_err(|e| ExportError::Encoder(map_hresult("MFCreateMediaType", e)))?;
                let block_align = channels.saturating_mul(2);
                unsafe {
                    configure_type(
                        &in_audio,
                        &[
                            (&MF_MT_MAJOR_TYPE, TypeValue::Guid(MFMediaType_Audio)),
                            (&MF_MT_SUBTYPE, TypeValue::Guid(MFAudioFormat_PCM)),
                            (&MF_MT_AUDIO_BITS_PER_SAMPLE, TypeValue::U32(16)),
                            (&MF_MT_AUDIO_SAMPLES_PER_SECOND, TypeValue::U32(rate)),
                            (
                                &MF_MT_AUDIO_NUM_CHANNELS,
                                TypeValue::U32(u32::from(channels)),
                            ),
                            (
                                &MF_MT_AUDIO_BLOCK_ALIGNMENT,
                                TypeValue::U32(u32::from(block_align)),
                            ),
                            (
                                &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                                TypeValue::U32(rate.saturating_mul(u32::from(block_align))),
                            ),
                        ],
                    )
                }
                .map_err(ExportError::Encoder)?;
                unsafe { writer.SetInputMediaType(stream, &in_audio, None::<&IMFAttributes>) }
                    .map_err(|e| {
                        ExportError::Encoder(map_hresult(
                            "IMFSinkWriter::SetInputMediaType(audio)",
                            e,
                        ))
                    })?;
                audio_stream = Some(stream);
                audio_state = Some(AudioTrackState {
                    pcm: conformed,
                    cursor: start_sample,
                    channels: usize::from(channels),
                    rate,
                });
            }
        }

        unsafe { writer.BeginWriting() }
            .map_err(|e| ExportError::Encoder(map_hresult("IMFSinkWriter::BeginWriting", e)))?;

        let frame_duration = (REFERENCE_TIME_PER_SECOND / i64::from(fps)).max(1);
        Ok(Self {
            writer,
            output: output.to_path_buf(),
            width: preset.width,
            height: preset.height,
            fps,
            frame_duration,
            video_stream,
            audio_stream,
            audio: audio_state,
            frames_written: 0,
            finished: false,
            hardware_requested: true,
        })
    }

    /// True when the sink writer was created with hardware transforms enabled.
    #[must_use]
    pub const fn hardware_requested(&self) -> bool {
        self.hardware_requested
    }

    #[must_use]
    pub const fn frames_written(&self) -> u64 {
        self.frames_written
    }

    fn write_audio_until(&mut self, end_sample: usize) -> Result<(), ExportError> {
        let (Some(stream), Some(state)) = (self.audio_stream, self.audio.as_mut()) else {
            return Ok(());
        };
        let total = state.pcm.frames();
        let target = end_sample.min(total);
        while state.cursor < target {
            let chunk_frames = (target - state.cursor).min(2048);
            let start = state.cursor;
            let ch = state.channels;
            let mut bytes = Vec::with_capacity(chunk_frames * ch * 2);
            for frame in start..start + chunk_frames {
                for c in 0..ch {
                    let sample = state
                        .pcm
                        .samples
                        .get(frame * ch + c)
                        .copied()
                        .unwrap_or(0.0);
                    let scaled = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                    bytes.extend_from_slice(&scaled.to_le_bytes());
                }
            }
            let sample = make_sample(&bytes)?;
            let time = (start as i64).saturating_mul(REFERENCE_TIME_PER_SECOND)
                / i64::from(state.rate.max(1));
            let duration = (chunk_frames as i64).saturating_mul(REFERENCE_TIME_PER_SECOND)
                / i64::from(state.rate.max(1));
            unsafe {
                sample
                    .SetSampleTime(time)
                    .map_err(|e| ExportError::Encoder(map_hresult("SetSampleTime(audio)", e)))?;
                sample.SetSampleDuration(duration).map_err(|e| {
                    ExportError::Encoder(map_hresult("SetSampleDuration(audio)", e))
                })?;
                self.writer
                    .WriteSample(stream, &sample)
                    .map_err(|e| ExportError::Encoder(map_hresult("WriteSample(audio)", e)))?;
            }
            state.cursor = start + chunk_frames;
        }
        Ok(())
    }
}

impl FrameEncoder for WmfEncoder {
    fn write_frame(&mut self, image: &RgbaImage) -> Result<(), ExportError> {
        if self.finished {
            return Err(ExportError::Encoder("encoder already finished".to_owned()));
        }
        if image.width != self.width || image.height != self.height {
            return Err(ExportError::Encoder(format!(
                "frame is {}x{} but encoder expects {}x{}",
                image.width, image.height, self.width, self.height
            )));
        }
        let nv12 = rgba_to_nv12(&image.data, self.width, self.height);
        let sample = make_sample(&nv12)?;
        let pts = (self.frames_written as i64).saturating_mul(self.frame_duration);
        unsafe {
            sample
                .SetSampleTime(pts)
                .map_err(|e| ExportError::Encoder(map_hresult("SetSampleTime(video)", e)))?;
            sample
                .SetSampleDuration(self.frame_duration)
                .map_err(|e| ExportError::Encoder(map_hresult("SetSampleDuration(video)", e)))?;
            self.writer
                .WriteSample(self.video_stream, &sample)
                .map_err(|e| ExportError::Encoder(map_hresult("WriteSample(video)", e)))?;
        }
        self.frames_written += 1;
        if let Some(state) = &self.audio {
            let end = ((self.frames_written as f64 / f64::from(self.fps.max(1)))
                * f64::from(state.rate)) as usize;
            self.write_audio_until(end)?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), ExportError> {
        if self.finished {
            return Ok(());
        }
        if self.frames_written == 0 {
            return Err(ExportError::Encoder("no frames were written".to_owned()));
        }
        if let Some(state) = &self.audio {
            let end = ((self.frames_written as f64 / f64::from(self.fps.max(1)))
                * f64::from(state.rate)) as usize;
            self.write_audio_until(end)?;
        }
        self.finished = true;
        unsafe { self.writer.Finalize() }
            .map_err(|e| ExportError::Encoder(map_hresult("IMFSinkWriter::Finalize", e)))?;
        let meta = std::fs::metadata(&self.output).map_err(|e| ExportError::Io(e.to_string()))?;
        if meta.len() == 0 {
            return Err(ExportError::Encoder(format!(
                "Media Foundation reported success but {} is empty",
                self.output.display()
            )));
        }
        Ok(())
    }
}

/// Reads visible display dimensions from `MF_MT_MINIMUM_DISPLAY_APERTURE` when present,
/// falling back to the coded frame size `(coded_w, coded_h)`.
fn read_visible_dimensions(mt: &IMFMediaType, coded_w: u32, coded_h: u32) -> (u32, u32) {
    // MFVideoArea layout: OffsetX (MFOffset=4 bytes), OffsetY (4 bytes), Area (SIZE=8 bytes).
    let mut area = [0_u8; 16];
    // SAFETY: `mt` is a valid IMFMediaType and `area` is a 16-byte stack buffer matching MFVideoArea.
    let ok = unsafe { mt.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) }.is_ok();
    if ok {
        let w = i32::from_le_bytes([area[8], area[9], area[10], area[11]]);
        let h = i32::from_le_bytes([area[12], area[13], area[14], area[15]]);
        if w > 0 && h > 0 && (w as u32) <= coded_w && (h as u32) <= coded_h {
            return (w as u32, h as u32);
        }
    }
    (coded_w, coded_h)
}

/// Copies an NV12 frame using `IMF2DBuffer::Lock2D` so hardware DXVA surfaces yield their exact
/// row pitch (fixing diagonal shearing on non-aligned and Snapdragon X ARM64 video frames).
fn copy_nv12_from_sample_2d(
    sample: &IMFSample,
    width: usize,
    height: usize,
    coded_h: usize,
) -> Option<Vec<u8>> {
    // SAFETY: `sample` is a live Media Foundation sample from ReadSample.
    let buffer = unsafe { sample.GetBufferByIndex(0) }.ok()?;
    let buf2d: IMF2DBuffer = buffer.cast().ok()?;
    let mut scanline0: *mut u8 = std::ptr::null_mut();
    let mut pitch: i32 = 0;
    // SAFETY: `buf2d` is a valid IMF2DBuffer; Lock2D pins memory until Unlock2D below.
    unsafe { buf2d.Lock2D(&mut scanline0, &mut pitch) }.ok()?;
    if scanline0.is_null() || pitch == 0 {
        let _ = unsafe { buf2d.Unlock2D() };
        return None;
    }
    let abs_pitch = pitch.unsigned_abs() as usize;
    if abs_pitch < width {
        let _ = unsafe { buf2d.Unlock2D() };
        return None;
    }
    let y_size = width.checked_mul(height)?;
    let chroma_h = height.div_ceil(2);
    let uv_size = width.checked_mul(chroma_h)?;
    let mut data = vec![0_u8; y_size + uv_size];
    let stride = pitch as isize;
    let coded_h = coded_h.max(height);

    // SAFETY: `scanline0` covers `coded_h` luma rows plus `coded_h.div_ceil(2)` chroma rows at `pitch`.
    unsafe {
        for y in 0..height {
            let src = scanline0.offset(y as isize * stride);
            let dst = y * width;
            std::ptr::copy_nonoverlapping(src, data.as_mut_ptr().add(dst), width);
        }
        let uv_base = scanline0.offset(coded_h as isize * stride);
        for y in 0..chroma_h {
            let src = uv_base.offset(y as isize * stride);
            let dst = y_size + y * width;
            std::ptr::copy_nonoverlapping(src, data.as_mut_ptr().add(dst), width);
        }
        let _ = buf2d.Unlock2D();
    }
    Some(data)
}

/// Fallback NV12 copy via `ConvertToContiguousBuffer` with safe coded-height UV plane inference.
fn copy_nv12_from_contiguous_sample(
    sample: &IMFSample,
    width: usize,
    height: usize,
    coded_h: usize,
    hint_stride: usize,
) -> Option<Vec<u8>> {
    // SAFETY: `sample` is a live Media Foundation sample from ReadSample.
    let buffer = unsafe { sample.ConvertToContiguousBuffer() }.ok()?;
    let mut ptr: *mut u8 = std::ptr::null_mut();
    let mut length = 0_u32;
    // SAFETY: Lock pins the contiguous buffer until Unlock below.
    unsafe { buffer.Lock(&mut ptr, None, Some(&mut length)) }.ok()?;
    let raw = if ptr.is_null() || length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(ptr, length as usize).to_vec() }
    };
    let _ = unsafe { buffer.Unlock() };

    let y_size = width.checked_mul(height)?;
    let chroma_h = height.div_ceil(2);
    let uv_size = width.checked_mul(chroma_h)?;
    let packed_total = y_size.checked_add(uv_size)?;

    let (src_stride, uv_src_base) = if raw.len() == packed_total {
        (width, y_size)
    } else {
        let mut stride = hint_stride.max(width);
        let coded_h = coded_h.max(height);
        // Infer hardware-aligned stride (64/128-byte pitch) if hint_stride doesn't divide evenly.
        let required_coded = stride.checked_mul(coded_h + coded_h.div_ceil(2))?;
        if raw.len() < required_coded {
            stride = width;
        }
        let uv_offset = if raw.len() >= stride.saturating_mul(coded_h + chroma_h) {
            stride.saturating_mul(coded_h)
        } else {
            stride.saturating_mul(height)
        };
        (stride, uv_offset)
    };

    if raw.len() < src_stride.checked_mul(height)?
        || raw.len() < uv_src_base.checked_add(src_stride.checked_mul(chroma_h)?)?
    {
        return None;
    }

    let mut data = vec![0_u8; packed_total];
    for y in 0..height {
        let src = y * src_stride;
        let dst = y * width;
        data[dst..dst + width].copy_from_slice(&raw[src..src + width]);
    }
    for y in 0..chroma_h {
        let src = uv_src_base + y * src_stride;
        let dst = y_size + y * width;
        data[dst..dst + width].copy_from_slice(&raw[src..src + width]);
    }
    Some(data)
}
