# PrismLab Feature Gap Matrix (Stage 1)

| Subsystem | Feature | Current State | Missing Functionality | Dependencies | Priority | Implementation Plan | Verification Method |
|---|---|---|---|---|---|---|---|
| Packaging | `PrismLab.exe` release binary | Partially implemented | Current binary is `nle-desktop.exe`; no version info/installer | `Cargo.toml`, Windows release script | P0 | Add `[[bin]] name = "PrismLab"` & repeatable release script | `cargo build --release` + launch smoke test |
| Media | Background import & probe | Implemented | Recursive folder UI progress bar widget | `nle-core::engine` | P2 | Optional progress bar in Media Storage header | `task_0_2_streaming_import_and_background_thumbnails` |
| Media | H.264/HEVC decode (Windows) | Implemented | Local `ffmpeg`/`ffprobe` not installed for ProRes/DNxHR/MKV/AV1 | `win_media.rs`, optional `ffmpeg` | P1 | Document optional `ffmpeg` setup & verify when present | `step1_real_playback_tests` |
| Media | Proxy generation & toggle | Partially implemented | No one-click UI proxy generator | `nle-core::export` | P2 | Queue background half-res proxy jobs & bind toggle | Proxy roundtrip test |
| Media | Bins & Smart Bins | Partially implemented | Bins are UI-only (not serialized in `Project`) | `model.rs`, `media_page.rs` | P2 | Persist bins/keywords/collections on `Project` | Save/load test |
| Timeline | Multi-track & multi-timeline | Implemented | Nested sequences, multicam, track grouping | `model.rs`, `engine.rs` | P2 | Add compound clips & multicam sync bin | Multi-timeline save/load test |
| Timeline | Roll / Slip / Slide UI modes | Partially implemented | Engine supports `slip_clip`/`roll_edit`; no UI tool toggles | `edit_page.rs`, `menus.rs` | P1 | Wire `T`/`R`/`W`/`S` tool modes in Edit toolbar | UI + engine integration test |
| Playback | Audio clock & sync | Partially implemented | WASAPI backend; 5-min 1080p30 drift test | `native/win_audio.rs` | P1 | Add WASAPI option & automated drift measurement | Drift test (< 1 frame) |
| Color | GPU `wgpu` pipeline | Disconnected | Interactive viewer & export use CPU path by default | `gpu.rs`, `grade.wgsl`, `export.rs` | P1 | Wire optional GPU path with CPU fallback | `gpu_grader_falls_back_to_cpu_and_matches_pipeline` |
| Color | Secondary grading, curves, scopes | Missing | Curves, qualifiers, power windows, tracker, vectorscope, histogram | `color.rs`, `color_page.rs` | P2 | Add curves + histogram + vectorscope computed from pixels | Golden pixel tests |
| Color | Full OCIO evaluation | Partially implemented | Config parsed for metadata only | `color.rs` | P3 | Evaluate supported 1D/3D/matrix transforms | OCIO golden test |
| Graph | Per-clip Fusion & Color graphs | Disconnected | UI graphs not stored per clip or run in `render_timeline_frame` | `model.rs`, `graph.rs`, `export.rs` | P0 | Serialize `ExecGraph` per clip & call in renderer | Viewer = Export pixel test |
| Audio | Track FX, EQ, pan, LUFS, automation | Partially implemented | No UI DSP rack, pan, loudness LUFS, or automation lanes | `audio.rs`, `fairlight_page.rs` | P1 | Wire DSP chain into `mix_timeline_audio` & `Fairlight` | Audio export parity test |
| Titles/Subs | Timeline title & caption overlays | Disconnected | SVG/Lottie/SRT live in Plugins page only | `titles.rs`, `captions.rs`, `export.rs` | P1 | Composite active title/caption layers in `render_timeline_frame` | Frame parity test |
| Export | Video + audio muxing (Windows) | Implemented | `FfmpegEncoder` audio muxing & post-export ffprobe check | `export.rs` | P1 | Mux mixed audio into `FfmpegEncoder` path too | `render_queue_exports_real_mp4_and_verifies_probe` |
| Export | Individual clips & saved presets | Partially implemented | UI only exports single combined range | `deliver_page.rs`, `assets.rs` | P2 | Add per-clip queue expansion & preset picker | Queue unit test |
| Interchange | EDL / FCPXML / OTIO | Implemented | Partial subset; AAF unsupported | `interchange.rs` | P2 | Validate against Resolve-exported samples | `phase6_formats_interchange_tests` |
| Plugins | Native OpenFX / VST3 / LV2 ABI | Missing | Manifest + process-isolated worker only | `plugins.rs` | P3 | Keep approval-gated behind sandboxed host processes | `phase7_plugins_assets_tests` |
| Collab/Cloud | `prismlab-server` & OAuth cloud | Placeholder | UI intro panels exist; backend not yet implemented | New crate / OS keychain | P3 | Implement behind separate feature/crate | Integration tests |
| Desktop | Remaining disabled menu rows | Placeholder | ~50+ secondary menu items still `enabled = false` | `menus.rs` | P2 | Wire each real action or label with disabled reason | `docs/button_audit.md` |
