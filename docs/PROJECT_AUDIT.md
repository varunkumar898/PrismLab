# PrismLab Project Audit (Stage 1)

**Date**: 2026-12-26  
**Repository**: `https://github.com/varunkumar898/PrismLab`  
**Version**: `0.1.0` (Rust edition `2024`, MSRV `1.85`, license `MIT OR Apache-2.0`)  
**Primary Target**: Windows desktop (`nle-desktop` → release target `PrismLab.exe`)  
**Audit Basis**: Direct inspection of `Cargo.toml`, `crates/nle-core`, `crates/nle-desktop`, `crates/nle-app`, and workspace tests on this Windows ARM64 host.

---

## 1. Workspace Inventory

| Crate | Path | Purpose | Key Dependencies |
|---|---|---|---|
| `nle-core` | `crates/nle-core` | Pure-Rust editing, media, color, GPU, audio, graph, export, captions, titles, interchange, plugins, asset library | `rayon`, `serde`, `serde_json`, `image`, `wgpu`, `pollster`, `quick-xml`, `windows` (Win32 only) |
| `nle-desktop` | `crates/nle-desktop` | Native desktop GUI (`eframe`/`egui`) with 8 workspace pages + Project Manager modal | `eframe`, `nle-core`, `serde`, `serde_json` |
| `nle-app` | `crates/nle-app` | Separate localhost async HTTP server shell (`web`/`tui` feature flags) | `nle-core`, `tokio`, `httparse`, `serde`, `serde_json` |

**Workspace Safety Lints (`Cargo.toml`)**:
- `unsafe_code = "deny"` (only `crates/nle-core/src/native/*` opts in)
- `missing_debug_implementations = "warn"`
- `clippy::all`, `clippy::unwrap_used`, `clippy::expect_used`, `clippy::panic` = `"warn"`

**Binary Naming Gap**: `crates/nle-desktop/Cargo.toml` currently builds `nle-desktop.exe`. Renaming/adding `[[bin]] name = "PrismLab"` for release delivery is tracked in Stage 8.

---

## 2. Classification Definitions
- **Implemented**: Fully functional, wired into the desktop app workflow, and verified by tests.
- **Partially implemented**: Real logic exists and works for core cases, but important capabilities remain incomplete.
- **Disconnected**: Engine module exists with tests, but is not yet wired end-to-end into the main timeline/export/desktop flow.
- **Placeholder**: Visible UI label, disabled menu item, or API stub with no real processing behind it.
- **Missing**: No meaningful implementation exists yet.

---

## 3. Subsystem Audit

### 3.1 Media Engine (`ffi.rs`, `media_engine.rs`, `native/win_media.rs`, `images.rs`)
- **Import, Probing & Background Workers**: **Implemented** — `start_import_folder` (recursive, depth ≤ 16, skips symlinks, no silent 64-file cap) and `start_import_paths` stream `ImportProgress` over a bounded `sync_channel(64)` with per-file errors and zero placeholder clips.
- **Video Decoding**: **Implemented (MP4/MOV H.264/HEVC on Windows; fallback pipe cross-platform)** — `WmfDecoder` (hardware DXVA/D3D11 with `IMF2DBuffer::Lock2D` NV12 stride handling) + `PersistentVideoPipe` in `FfmpegSubprocessAdapter`. Note: `ffmpeg`/`ffprobe` are **not** installed on this local host, so ProRes/DNxHR/MKV/AV1 decode paths are not locally tested.
- **Audio Decoding**: **Partially implemented** — WAV (`load_wav_file`) and Windows `WmfDecoder::decode_all_audio()` work; compressed cross-platform formats require `ffmpeg`.
- **Thumbnails & Frame Cache**: **Implemented** — non-blocking `"prismlab-thumbs"` worker (bounded `sync_channel(32)`, 128-entry cache, `108px` crisp aspect-correct filmstrips) + bounded `RgbaFrameLru` (64 frames / 256 MB).
- **Offline Detection & Relink**: **Implemented** — `[OFFLINE]` badge + folder relink search on Media page.
- **Proxy Generation & VFR Handling**: **Partially implemented** — `MediaAsset::proxy_path` and proxy/keyframe index structs exist; automated UI proxy creation and full VFR timestamp mapping are incomplete.

### 3.2 Timeline & Editing Engine (`model.rs`, `engine.rs`, `commands.rs`, `shortcuts.rs`)
- **Multi-Track & Multi-Timeline**: **Implemented** — new projects start with `V1–V3` and `A1–A2`; single-row `Timelines:` tab strip on Edit + dropdown switcher on Fairlight; `create_timeline`, `switch_timeline`, `close_active_timeline`; dragging a clip above the top track auto-creates a new Video track.
- **Non-Destructive Ops**: **Implemented** — select, blade split, lift/ripple delete, frame-accurate trim, move across tracks, snapping, linked selection, insert/overwrite/append, delete gaps, copy/paste, transitions (`Cross Dissolve`, `Dip to Color`), markers, In/Out marks, undo/redo.
- **Lazy Immutable Snapshots**: **Implemented** — `RwLock<(u64, Arc<Project>)>` prevents eager cloning on edits; `mark_view_changed()` prevents playhead moves from dirtying the project.
- **Safe Persistence**: **Implemented** — synced atomic save (`File::create` → `write_all` → `sync_all` → `rename` + `.tmp` cleanup), `current_project_path` tracking, corrupt-load preservation, 30 s autosave, crash recovery.
- **Advanced Modes (Roll/Slip/Slide UI, Multicam, Nested Sequences, Track Grouping)**: **Partially implemented / Missing** — engine has `slip_clip` / `roll_edit`, but UI tool modes, multicam, nested sequences, and track grouping are not complete.

### 3.3 Playback & Preview (`playback.rs`, `engine.rs`, `preview.rs`)
- **Real Decoded Preview & Render Parity**: **Implemented** — `preview_frame` and export both call `export::render_timeline_frame` (grades, LUTs, working space, `ClipTransform`, transitions). Interactive Edit/Cut/Color/Deliver previews run at `960×540` for smooth switching.
- **Real Audio Output & Sync**: **Partially implemented** — Windows `waveOut` backend (`native/win_audio.rs`) drives `AudioClock`; WASAPI low-latency backend and 5-minute 1080p30 drift verification test are pending.

### 3.4 Color Processing & GPU (`color.rs`, `gpu.rs`, `grade.wgsl`)
- **Primary Grade, LUTs & Scopes**: **Implemented** — Lift/Gamma/Gain/Offset/Contrast/Saturation, `.cube`/`.3dl` LUT loading persisted in `project.lut_path`, `LinearRec709`/`AcesCg` working spaces, live RGB parade + luma waveform computed from real pixels.
- **GPU Compute (`wgpu`)**: **Disconnected / Partially implemented** — `gpu.rs` + `grade.wgsl` compile and pass fallback tests against CPU grading, but interactive UI preview and export default to CPU `ColorPipeline`.
- **OCIO / Secondary Grading / Qualifiers / Power Windows / Vectorscope / Curves**: **Partially implemented / Missing** — OCIO config parser exists (metadata only, not full transform evaluation); curves, qualifiers, power windows, tracker, and vectorscope are missing.

### 3.5 Node Graph & Compositing (`graph.rs`, `nodes.rs`, `fusion_page.rs`)
- **Executable Graph Core**: **Partially implemented** — `ExecGraph` supports topological sort, cycle detection, bypass, and frame evaluation inside the Fusion viewer; Color Effects library clicks add real nodes to `color_graph`.
- **Timeline / Export Integration**: **Disconnected** — per-clip Fusion and Color node graphs are stored in UI state (`StudioApp`), not yet serialized per clip or executed inside `export::render_timeline_frame`.

### 3.6 Audio Post-Production (`audio.rs`, `native/win_audio.rs`, `fairlight_page.rs`)
- **PCM Waveforms & Peak Meters**: **Implemented** — 256-bin per-clip time-aligned PCM waveforms on Edit & Fairlight; live `dBFS` peak meters on Media, Cut, and Fairlight.
- **DSP & Mixing**: **Partially implemented** — `mix_timeline_audio` works and muxes into Windows `WmfEncoder` video exports; UI lacks per-track EQ, compressor, gate, limiter, reverb, pan, automation curves, and LUFS loudness metering.

### 3.7 Titles, Graphics & Captions (`titles.rs`, `captions.rs`, `plugins_page.rs`)
- **SVG / Lottie Titles, Font Inspection & Captions (SRT/WebVTT/ASS)**: **Implemented** inside the Plugins/Ecosystem page with unit/property/fuzz tests.
- **Timeline-Integrated Titles & Subtitle Tracks**: **Disconnected / Missing** — title overlays and subtitle tracks are not yet composited directly inside `render_timeline_frame`.

### 3.8 Rendering & Export (`export.rs`, `deliver_page.rs`)
- **Render Queue & Atomic Output**: **Implemented** — bounded worker pool, progress, cancellation, temp-file cleanup on failure/cancel, `Entire Timeline` / `In/Out Range`, estimated file size, real mini-timeline scrubbing.
- **Encoders**: **Implemented (Windows `WmfEncoder` H.264/HEVC + audio muxing, PNG sequences, WAV); `FfmpegEncoder` cross-platform when installed**.
- **Individual Clips Mode / Saved Render Presets / Output Validation Dialog**: **Partially implemented**.

### 3.9 Interchange, Plugins & Ecosystem (`interchange.rs`, `plugins.rs`, `assets.rs`)
- **EDL / FCPXML / OTIO**: **Implemented (subset)** — roundtrip tested in `phase6_formats_interchange_tests.rs`; AAF intentionally returns an explicit unsupported error.
- **Plugin Isolation**: **Partially implemented** — manifest discovery + process-isolated JSON-over-stdio worker (`prismlab-sample-plugin`) with crash/timeout containment. Native OpenFX/VST3/LV2 binary ABI hosting is not yet implemented.
- **Asset Library**: **Implemented** — versioned records, tags, search, export presets, thumbnails, JSON manifest persistence.

### 3.10 Desktop UI & Controls (`crates/nle-desktop/src/*.rs`)
- Core navigation, Media, Cut, Edit, Fusion, Color, Fairlight, Deliver, Plugins, Project Manager (`Local`/`Network`/`Cloud`), and Project Settings modal all compile and run cleanly.
- **Remaining Disabled Menu Rows**: `menus.rs` still contains disabled placeholder rows for unimplemented features (e.g., `Fade In/Out`, `Multicam`, `Detect Scene Cuts`, `Join Clips`, `Record Voiceover`, `Macro Editor`, `Auto Color`, `Console`, `Scripts`).
- **Network/Cloud Sync**: `project_manager.rs` provides honest UI panels; `prismlab-server` collab backend and direct Google Drive/OneDrive/S3 OAuth/PKCE backends are not yet implemented.
