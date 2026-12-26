# Phase 0, Task 0.3 / Phase 2, Task 2.1 — Decode Backend Decision Record

**Status**: Accepted & Implemented (`WmfDecoder` + `PersistentVideoPipe` + bounded `RgbaFrameLru`)  
**Date**: 2026-12-26  
**Primary target**: Windows (including Windows ARM64 / Snapdragon X); Linux must continue to build and pass CI.

---

## 1. Candidates Compared

| Criterion | A. Persistent `ffmpeg` pipes | B. FFmpeg libraries (`libav*` FFI) | C. Windows Media Foundation (`WmfDecoder`) |
| :--- | :--- | :--- | :--- |
| **Setup & distribution** | Requires user-supplied `ffmpeg` / `ffprobe` next to app or on `PATH` (currently absent on this dev machine). Zero extra Rust deps. | Requires C toolchain + prebuilt/bundled `libavcodec`/`libavformat`/`libswscale`/`libavutil` for every target (Win x64, Win ARM64, Linux, macOS). Heavy CI & build complexity. | Built into Windows (zero external binaries, zero C toolchain). Already implemented in `crates/nle-core/src/native/win_media.rs`. |
| **Real-time 1080p30 playback** | Good for sequential reads via persistent rawvideo stdout pipe; seek requires respawning or `-ss` restart (~50–200 ms latency). High pipe memory copy overhead. | Best cross-platform latency and seeking control. Zero pipe overhead. | **Native hardware DXVA / D3D11 decode** (verified `hardware_path=true` on Windows ARM64). Fast seek via `IMFSourceReader::SetCurrentPosition`. |
| **Codec coverage** | Broadest (H.264, HEVC, ProRes, DNxHR, AV1, VP9, MKV, MXF, FLAC, MP3, etc.). | Broadest (same as `ffmpeg`, minus optional GPL codecs unless enabled). | Strong for consumer/prosumer MP4/MOV/H.264/HEVC/AAC (AV1/VP9/ProRes depend on installed OS extensions). |
| **Safety & `unsafe` footprint** | Zero `unsafe` (pure subprocess I/O). | Large FFI surface (`libav*` raw pointers, manual refcounting, ABI version churn). | Small, isolated `native::win_media` module (`windows` crate 0.62.2, already audited and tested with `IMF2DBuffer::Lock2D`). |
| **License impact (`MIT OR Apache-2.0` repo)** | **Cleanest**: optional external subprocess, not linked or bundled. User's build may be LGPL-2.1+ or GPL-2.0+. | **Highest legal risk**: linking LGPL-2.1+ dynamically requires relinking compliance and excluding `--enable-gpl` / `--enable-nonfree` codecs (e.g. `libx264`). Static linking triggers GPL/LGPL obligations incompatible with unrestricted MIT/Apache-2.0 distribution. | **Clean**: system OS API (Windows SDK / `windows` crate is MIT OR Apache-2.0). No GPL/LGPL binaries bundled or linked. |
| **Linux / CI support** | Works everywhere `ffmpeg` is installed. | Requires `apt` dev packages + version-matched bindings on Linux CI. | Windows-only; Linux needs a fallback behind `MediaDecoder`. |

---

## 2. Decision

**Hybrid Dual-Backend Architecture behind the existing `MediaDecoder` trait (no new crate dependencies):**

1. **Primary on Windows (`#[cfg(windows)]`)**: **Windows Media Foundation (`WmfDecoder`)** — native, hardware-accelerated D3D11 DXVA decode with zero external binary requirement, zero GPL/LGPL exposure, and already passing real roundtrip + unaligned `478×270` H.264 tests on Windows ARM64.
2. **Cross-platform / extended-codec fallback (`Linux` + containers WMF cannot open, e.g. MKV/ProRes/DNxHR)**: **Persistent `ffmpeg` subprocess pipe** (`FfmpegPipeDecoder` in Task 2.2), replacing the current spawn-per-frame `FfmpegSubprocessAdapter` decode path. Still invoked strictly as an optional external tool found via `resolve_tool` (never bundled or linked).
3. **In-crate still images & WAV**: Continue using `images::load_image_file` and `audio::load_wav_file` directly (zero external dependency, instant decode).

**Not chosen (for now)**: Direct `libav*` FFI linking — deferred because of LGPL/GPL compliance overhead, Windows ARM64 packaging complexity, and large `unsafe` surface. May be revisited in Phase 8 only if a concrete codec/latency gap cannot be solved by WMF + persistent `ffmpeg` pipes.

---

## 3. License Impact Summary
- **No new Cargo dependencies** are added for Task 0.3 / Task 2.2.
- `windows` (`0.62.2`, `MIT OR Apache-2.0`) is recorded in `Cargo.toml`, `Cargo.lock`, and `THIRD_PARTY_LICENSES`.
- **Zero GPL/LGPL code** is linked or bundled inside PrismLab.
- Optional `ffmpeg`/`ffprobe` remain external user-supplied subprocesses, preserving PrismLab's `MIT OR Apache-2.0` licensing.

---

## 4. Implemented Architecture (Task 0.3)
1. `FfmpegSubprocessAdapter` ([ffi.rs](../crates/nle-core/src/ffi.rs)) maintains a `PersistentVideoPipe` (`Child` + `BufReader<ChildStdout>`) for sequential reads and short forward skips, only respawning on backward/distant seeks.
2. `FfmpegRenderSource` ([export.rs](../crates/nle-core/src/export.rs)) holds one persistent `Box<dyn MediaDecoder>` per asset (`WmfDecoder` on Windows first, `FfmpegSubprocessAdapter` fallback), fronted by a bounded `RgbaFrameLru` (64 frames / 256 MB).
3. In-crate still images (`images::load_image_file`) and WAV (`audio::load_wav_file`) decode directly with zero external dependencies.
4. Verified via `lru_frame_cache_and_engine_playback_session_on_real_mp4` and `mf_decode_unaligned_width_no_stride_shearing` in `step1_real_playback_tests.rs`.
