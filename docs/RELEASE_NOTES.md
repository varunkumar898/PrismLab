# PrismLab — Phase 8 Release Notes & Verification Status

**Date**: 2026-12-26  
**Target verified**: Windows ARM64 (`rustc 1.99.1`, `cargo 1.99.1`)  
**CI verified**: GitHub Actions `windows-latest` & `ubuntu-latest` (`.github/workflows/ci.yml`)

## 1. Completed Milestones (Phases 1–8)
- **Phase 1 — Media In**: Drag-and-drop & quoted/Unicode path import, `resolve_tool` (`PRISMLAB_FFMPEG_DIR` → app dir → `PATH`), background import with per-file errors & no 64-file cap, Media viewer shows selected pool clip, freely trimmable still images, native video aspect ratio across all viewers, offline detection & relink, safe failed-project-load handling.
- **Phase 2 — Playback & Audio**: Decode backend decision record (`PHASE2_DECODE_DECISION.md`), persistent `ffmpeg` stdout pipe, bounded `O(1)`-evicting LRU frame cache, `PlaybackSession` wired to `EditorEngine` & UI, real `waveOut` audio output driving `AudioClock`, loop toggle, real PCM waveforms & live `dBFS` meters, linked V1+A1 timeline layout, and hardware DXVA `IMF2DBuffer::Lock2D` NV12 stride fix.
- **Phase 3 — Cut & Edit**: Honest UI/menu/shortcut audit (`PHASE3_UI_AUDIT.md`), linked clip IDs, insert/overwrite/slip/roll/snap, add/remove/reorder tracks, copy/paste, marker delete, `ClipTransform` Inspector sliders, transitions & title clips, periodic 30 s atomic autosave.
- **Phase 4 — Color**: Native-aspect Color viewer with live RGB Parade scopes, project LUT persistence (`project.lut_path`), viewer-vs-export pixel parity verified within `±1` channel.
- **Phase 5 — Fairlight / Audio**: Replaced synthetic meters and hardcoded `-14.0 LUFS` with real live `dBFS` peak meters, green audio clip capsules with real PCM waveforms, Bus 1 fader scaling, and track mute.
- **Phase 6 — Deliver / Export**: Default `MP4 / H264 / 8-bit / 1080p`, `Wav` option, real media export (`ExportSourceMode::Media` always), project LUT loaded on export, native Windows Media Foundation fallback, atomic `<stem>.prismlab_tmp.<ext>` temp-file rename on clean finish, verified with `win_media::probe_file`.
- **Phase 7 — Fusion / Compose**: Live `ExecGraph` evaluated at native clip dimensions with revision/fingerprint caching.
- **Phase 8 — Performance & Release**: User guide, release notes, third-party license audit (`windows 0.62.2` added), and 100-clip long-project stress test.

## 2. Not Tested / Future Work
- **Apple M1 / macOS VideoToolbox**: not tested (no macOS hardware).
- **Linux runtime GUI**: compile & `nle-core` tests verified on CI `ubuntu-latest`; interactive desktop GUI not manually tested.
- **`ffmpeg`/`ffprobe` live subprocess runs**: not tested locally (neither binary is installed on `PATH` on this host).
- **Windows installer (MSI / Inno Setup / WiX)**: not packaged yet; distribute via `cargo build --release --package nle-desktop`.
- **Full timeline audio mixdown into `WmfEncoder` queue exports**: planned follow-up.
- **5-minute 1080p30 A/V drift benchmark**: not tested yet.
