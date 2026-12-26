# PrismLab

Lightweight, pure-Rust non-linear video editor (`#![forbid(unsafe_code)]`, MSRV 1.85) featuring a
native `eframe`/`egui` desktop studio interface, a bounded-memory streaming media backend for
100GB+ files, and a localhost HTTP API shell.

## Workspace Crates

- **`crates/nle-core`**: Timeline model, non-destructive undo/redo stack, keyboard shortcut engine,
  bounded `rayon` thread pool, `#[repr(C)]` FFI media decoder boundary, and the backend modules below.
- **`crates/nle-desktop`**: Native desktop shell with centered 75% Project Manager, 13 top menus,
  monochrome vector icons, hover tooltips, neutral dark-slate palette, and 8 resizable workspace pages
  (**Media, Cut, Edit, Fusion, Color, Fairlight, Deliver, Plugins**).
- **`crates/nle-app`**: Localhost-only HTTP API/static UI server built on `tokio` + `httparse`
  (bounded request sizes, header/body timeouts, connection concurrency limit, structured errors).

## Backend Modules (`nle-core`)

| Module | Responsibility |
|---|---|
| `model`, `commands`, `shortcuts` | Project/timeline/media model, undo-redo command stack, shortcut catalog |
| `media_engine`, `ffi`, `paths` | O(1)-memory chunked file source, keyframe index, byte-budgeted LRU frame cache, 8/10/12-bit & float descriptors, rational FPS, Smart Copy profile policy, ffmpeg/ffprobe subprocess adapter |
| `playback` | Bounded decode/audio/UI workers, audio-master clock, seek/scrub session, dropped-frame telemetry |
| `color` | Color-managed working spaces (Linear Rec.709 / ACEScg), real-frame grading, `.cube` / `.3dl` LUT parsing, OCIO config metadata, real-pixel scopes |
| `gpu` | `wgpu` compute grading shader (`grade.wgsl`) with automatic CPU fallback (`grade_with_fallback`) |
| `graph` | Executable node DAG: topological order, cycle detection, keyframed parameters, bypass, evaluation; desktop nodes convert via `to_exec_graph` |
| `audio` | WAV parse/encode, PCM conform/mixdown/timeline mix, DSP (biquad filters, gain, fades, DC removal, normalize, limiter, soft clip, meters, peaks), paced playback worker |
| `export`, `images`, `captions`, `titles`, `interchange` | Render queue (progress/cancel/errors/presets, strict Smart Copy), PNG/JPEG/TIFF/WebP + in-crate OpenEXR/DPX 10-bit, SRT/WebVTT/ASS, safe SVG/Lottie rasterizer, font license metadata, CMX3600 EDL/FCPXML/OTIO (AAF explicitly rejected) |
| `plugins` + `prismlab-sample-plugin` bin | OpenFX/VST3/LV2 bundle discovery, JSON manifests, license audit, process-isolated JSON-lines worker hosting with timeout and crash quarantine, sample worker |
| `assets` | Asset library records, tags, version history/checkout, JSON manifest persistence, PNG thumbnails, search, export presets |
| `engine` | `EditorEngine` facade tying preview rendering, grading, graph, render queue, plugins and asset library together |

## Build & Verify

```powershell
cargo check --workspace --all-targets --offline
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo test --workspace --offline
cargo run -p nle-desktop --offline
cargo run -p nle-app --offline
```

`nle-app` is excluded from `default-members`, so pass `--workspace` (or `-p nle-app`).

## Test Suites

| Test target | Coverage |
|---|---|
| `nle_tests` | Baseline model, undo/redo, shortcuts, media engine, adapter descriptors |
| `phase3_playback_tests` | Playback workers, audio-master sync, seeking/scrubbing, dropped-frame telemetry |
| `phase4_color_graph_tests` | Grading math, working spaces, `.cube`/`.3dl` LUTs, scopes, OCIO metadata, DAG graph, wgpu/CPU fallback |
| `phase5_audio_export_tests` | WAV, DSP, mix, playback worker, presets, Smart Copy, render queue PNG export/cancel/failure |
| `phase6_formats_interchange_tests` | Raster/EXR/DPX images, captions, SVG/Lottie/font metadata, EDL/FCPXML/OTIO, proptest fuzzing |
| `phase7_plugins_assets_tests` | Plugin discovery/manifests/license audit, worker ops/crash/timeout containment, base64, assets/versions/search/presets/thumbnails/manifest, proptest fuzzing |
| `nle-app` unit tests | HTTP parser limits, methods, timeouts, concurrency |

## Known Limitations / TODOs

- Native OpenFX / VST3 / LV2 C ABI hosting is **not** linked (no SDKs in this offline build): bundles
  are discovered and validated from open JSON manifests, and effects run through process-isolated
  JSON-lines worker executables. Bridging to the native C ABIs remains a TODO.
- Camera RAW import is reported as `Unsupported`; a real demosaic pipeline is a TODO.
- OCIO support covers config metadata/role parsing and built-in working-space transforms, not
  arbitrary OCIO transform graphs (a full OCIO library integration is a TODO).
- AAF export returns an explicit `Unsupported` error instead of emitting an invalid container.
- Audio playback runs through a paced worker and injectable sink; a real hardware audio device sink
  is not implemented.
- `ffmpeg`/`ffprobe` are optional external tools. When absent, media probing falls back to in-crate
  image/WAV readers or online placeholders, and export jobs other than PNG sequence fail honestly.
- Desktop viewers display engine-rendered preview frames rather than live ffmpeg decode in the UI.
- EXR support covers uncompressed scanline HALF/FLOAT files; compressed/tiled/deep EXR is rejected.
