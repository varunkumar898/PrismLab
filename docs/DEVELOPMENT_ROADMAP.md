# PrismLab Development Roadmap

Aligned with the 8-stage execution plan (prioritizing working end-to-end editing and rendering before advanced extensions).

| Stage | Goal | Current Status | Key Remaining Work |
|---|---|---|---|
| **Stage 1** | Repository audit, baseline tests, feature-gap matrix | **Complete** | Keep `docs/FEATURE_GAP_MATRIX.md` updated as gaps close |
| **Stage 2** | Real media pipeline (import, probe, decode, preview, seek, A/V sync) | **Mostly Complete** | WASAPI backend, 5-min 1080p30 drift benchmark, optional `ffmpeg` test pass |
| **Stage 3** | Functional editing (multi-track, multi-timeline, undo/redo, persistence) | **Mostly Complete** | UI Roll/Slip/Slide modes, persistent bins/smart bins, compound clips |
| **Stage 4** | Real color processing (CPU/GPU, LUTs, scopes, curves) | **In Progress** | Connect `gpu.rs` optional path to viewer/export, add curves + histogram + vectorscope |
| **Stage 5** | Real rendering (effects, audio mixing, encoding, validation) | **Mostly Complete** | `FfmpegEncoder` audio muxing, individual clip exports, post-export probe validation |
| **Stage 6** | Professional post-production (per-clip node graph, titles/subs on timeline, audio DSP) | **Pending** | Serialize & execute per-clip Fusion/Color `ExecGraph`, composite titles/SRT, track EQ/compressor/LUFS |
| **Stage 7** | Interchange, plugins & documented hardware SDK readiness | **Pending** | Resolve sample roundtrips, native OpenFX/VST3/LV2 hosting (approval-gated) |
| **Stage 8** | Windows release (`PrismLab.exe`) | **Pending** | Add `[[bin]] name = "PrismLab"`, release optimization, memory/perf profiling, icon/version metadata, packaging |

## Mandatory End-to-End Acceptance Flow
1. Launch `PrismLab.exe` → Create project → Import real video → Probe metadata
2. Decode real frames → Display in viewer → Play/Pause → Seek/Scrub smoothly
3. Place on timeline (`V1–V3` / `A1–A2`) → Apply color adjustment → See processed result
4. Save project → Reopen → Verify edit intact → Export real video+audio file → Validate output
