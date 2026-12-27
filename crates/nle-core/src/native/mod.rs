//! Isolated native platform backends.
//!
//! Every submodule in this directory is the *only* place where `unsafe` is permitted (via a
//! module-level `#![allow(unsafe_code)]`). Each module exposes a small, safe Rust API used by the
//! rest of `nle-core`; no raw handles, COM pointers or OS types leak across the boundary.
//!
//! - Windows: Media Foundation decode/encode (`win_media`) and waveOut audio output (`win_audio`).
//! - macOS: VideoToolbox is not built or tested in this environment; the platform falls back to the
//!   FFmpeg subprocess adapter when available.
//! - Other platforms: fall back to the FFmpeg subprocess adapter when available.

#[cfg(windows)]
pub mod win_audio;
#[cfg(windows)]
pub mod win_media;
#[cfg(windows)]
pub mod win_sys;

/// Returns a human-readable description of the native video backend compiled into this build.
#[must_use]
pub fn video_backend_name() -> &'static str {
    #[cfg(windows)]
    {
        "Windows Media Foundation (D3D11 DXVA decode path + SinkWriter encode)"
    }
    #[cfg(not(windows))]
    {
        "No native video backend on this platform/build (FFmpeg subprocess fallback)"
    }
}
