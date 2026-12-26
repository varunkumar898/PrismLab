# PrismLab Architecture

PrismLab is a modular Rust workspace (`edition = "2024"`, `MIT OR Apache-2.0`) designed to keep the desktop UI non-blocking, `unsafe` strictly isolated, and all preview/export rendering unified on one path.

## 1. Layered Workspace Design

```text
crates/nle-desktop (eframe / egui UI)
  ├── Pages: Media, Cut, Edit, Fusion, Color, Fairlight, Deliver, Plugins
  ├── Modals: Project Manager (Local / Network / Cloud), Project Settings, Keyboard Shortcuts
  └── Reads immutable Arc<Project> snapshots; dispatches typed engine methods & Actions
        │
        ▼
crates/nle-core (pure-Rust engine, unsafe_code = "deny" outside native::*)
  ├── Model & Persistence   model.rs, commands.rs, paths.rs
  │     • Versioned Project JSON (extra_timelines, media_pool, lut_path)
  │     • UndoStack + validation + next_id recalculation + synced atomic save
  ├── Engine Orchestrator   engine.rs, shortcuts.rs
  │     • Lazy RwLock<(u64, Arc<Project>)> snapshots (zero eager clones on edit)
  │     • Streaming background import ("prismlab-import", sync_channel(64))
  │     • Background thumbnail worker ("prismlab-thumbs", sync_channel(32))
  ├── Media & Platform FFI  ffi.rs, media_engine.rs, native/{mod,win_media,win_audio}.rs
  │     • WmfDecoder / WmfEncoder (Windows DXVA/D3D11 + IMF2DBuffer::Lock2D)
  │     • PersistentVideoPipe fallback (optional external ffmpeg/ffprobe)
  │     • waveOut real-time audio output + AudioClock master clock
  ├── Render & Export       export.rs, color.rs, gpu.rs, grade.wgsl, graph.rs
  │     • Single render_timeline_frame path for BOTH viewer and export
  │     • ClipTransform, Cross Dissolve / Dip to Color, Grade, LUT, Working Space
  │     • Bounded RgbaFrameLru (64 frames / 256 MB) + RenderQueue worker pool
  ├── Audio DSP             audio.rs
  │     • WAV reader/writer, mix_timeline_audio, pcm_peaks_f32 (256-bin per-clip)
  └── Ecosystem             images.rs, titles.rs, captions.rs, interchange.rs, plugins.rs, assets.rs
        • PNG/JPEG/TIFF/WebP/EXR/DPX, SVG/Lottie, SRT/WebVTT/ASS, EDL/FCPXML/OTIO
        • Process-isolated plugin worker (JSON-over-stdio, timeout & crash containment)

crates/nle-app (separate localhost HTTP server shell)
  └── Async tokio + httparse server reusing nle-core
```

## 2. Concurrency & Safety Rules
- **Bounded work**: `rayon` worker pool (clamped `1..=8`), bounded `sync_channel` queues for import (`64`), thumbnails (`32`), and export queue (`2` workers).
- **Non-blocking UI**: probing, import, thumbnails, and exports run off the UI thread; interactive Edit/Cut/Color/Deliver previews render at `960×540` while exports render at full preset resolution.
- **Safety boundary**: `unsafe_code = "deny"` workspace-wide; only `crates/nle-core/src/native/*` uses `unsafe` for Win32 Media Foundation and `waveOut` bindings.
- **No silent corruption**: atomic saves use `File::create` → `write_all` → `sync_all` → `rename` with `.tmp` cleanup; failed loads never modify the open project or the file on disk.
