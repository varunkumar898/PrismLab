# PrismLab

A **free, open-source**, modular **Rust non-linear video editor (NLE)** built for crisp studio responsiveness, frame-accurate editing, unified preview/export rendering, and cross-platform audio/video processing on **Windows (x86_64 & ARM64), macOS, and Linux**.

**Everyone is welcome to contribute!** Bug reports, feature requests, documentation, and pull requests are all open — see [CONTRIBUTING.md](CONTRIBUTING.md) or click the **Report** capsule button in the top-right corner of the app to open a pre-filled GitHub issue.

> **Design Principles:** Free & open source (MIT OR Apache-2.0) · Non-blocking background workers · `unsafe_code = "deny"` outside isolated `native/*` modules · Single `render_timeline_frame()` pipeline for viewer preview and export · Zero hardcoded user paths, secrets, or demo telemetry.

---

## Features Implemented

### Editing & Timeline
- **SMPTE Timecode:** Integer-frame timebase with `01:00:00:00` default timeline start (`DEFAULT_TIMELINE_START_HOUR`), `format_timeline_frames(...)`, and `29.97` drop-frame (`;`) support (`format_drop_frame_2997`).
- **Linked A/V Editing:** Atomic trim/split synchronization via `linked_clip_id`, per-parameter keyframes (`◆`/`◇` toggles, linear interpolation across transform/crop/opacity).
- **Cut & Edit Workspaces:** Dual-timeline navigation, working `Quick Export` → Deliver switch, accurate dirty-state `Edited` badge, inline **Edit `Mixer` drawer** (track mute toggles, `FX → DY → EQ` chain label, live stereo meter readout), and undoable command stack.

### Media Management & Dynamic OS Telemetry
- **Live Disk Usage %:** Real-time Win32 `GetDiskFreeSpaceExW` query isolated in `crates/nle-core/src/native/win_sys.rs`, rendered dynamically per drive (`Drive (X:) (Usage: XX%)`).
- **Media Pool Badges:** Embedded-audio (`♪`) indicator, cross-timeline red "used" underline (`Project::usage_count_for_asset`), offline badge with relink action, and streaming background import/thumbnailing.

### Audio Engine & Fairlight Workspace
- **Bidirectional Audio Scrubbing:** Random-access Hann-windowed PCM grain reader (`read_scrub_grain`, `rate ∈ [-8.0, +8.0]`) wired into both **Edit** and **Cut** ruler scrubbing, updating live stereo peak meters even while paused.
- **ITU-R BS.1770-1 Loudness Metering:** Stateful `LoudnessMeter` tracking `Momentary`, `Short`, `Short Max`, `Range (LRA)`, `Integrated (LUFS)`, and `True Peak (dBFS)` with live **`Reset LUFS`** control.
- **Lightweight Pure-Rust DSP Kernels (`apply_studio_audio_fx`):** Zero-bloat processing for `Gain`, `Soft Clipper`, `Limiter`, `Noise Reduction`, `Stereo Width`, `Stereo Fixer`, `LFE Filter`, `Fairlight EQ` / `Vocal Channel`, `Multiband Compressor`, `Echo`, `Reverb`, `Flanger`, `Modulation`, and `Pitch`, plus pass-through metering slots.
- **Interactive Drawers:** Searchable **22-processor Audio FX Rack** and **`ADR` cue drawer** (`List / Record / Setup`, `New Cue`).

### Color Grading, Compositing & FX Catalogs
- **Color Page:** Searchable **19-family FX Library** (`RESOLVE_FX_FAMILIES`) wired to insert compositor nodes, color-coded **Primaries - Color Bars** (`LIFT`, `GAMMA`, `GAIN`, `OFFSET`) with tabular numeric readouts, and SMPTE `01:00:00:00` viewer timecode.
- **Fusion / Node Compositor:** Executable DAG (`ExecGraph`) with cycle detection, topological ordering, bypass toggles, and collapsible browsers for **25 node categories** (`FUSION_NODE_CATEGORIES`) and **19 FX filter families**.
- **Studio Theme & Icons:** Deep-charcoal neutral palette, semantic accent tokens (`theme.rs`), and vector dock/badge/transport glyphs (`icons.rs`).

### Deliver & Release Packaging
- **Export Pipeline:** Native Windows Media Foundation (`WmfEncoder`) + optional FFmpeg subprocess fallback, PNG sequences, and audio muxing.
- **Deliver Controls:** `RenderMode::SingleClip | IndividualClips` toggle, `Entire Timeline` / `In/Out Range`, and unified live **`Estimated File Size`** calculation (`estimate_export_bytes` / `format_bytes_human`).
- **Release Packager:** Repeatable `scripts/package_release.ps1` script producing `dist/PrismLab-v<version>-windows.zip` with SHA-256 checksum.

---

## Architecture

```mermaid
flowchart TD
    UI["crates/nle-desktop (eframe / egui)<br/>Media · Cut · Edit · Fusion · Color · Fairlight · Deliver · Plugins"]
    APP["crates/nle-app<br/>Localhost HTTP Shell"]
    CORE["crates/nle-core (pure Rust engine)<br/>Model · UndoStack · Audio DSP · BS.1770-1 · ExecGraph · Color · Export"]
    NATIVE["crates/nle-core/src/native/*<br/>Win32 Media Foundation · waveOut · GetDiskFreeSpaceExW"]

    UI --> CORE
    APP --> CORE
    CORE --> NATIVE
```

---

## Build, Test & Release

```bash
# Check & strict lint
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings

# Run core library unit tests
cargo test --workspace --lib

# Build & run desktop app
cargo build -p nle-desktop --bin PrismLab
cargo run -p nle-desktop --bin PrismLab

# Package Windows release zip + SHA-256 checksum
powershell -ExecutionPolicy Bypass -File scripts/package_release.ps1 -Version 0.1.0
```

### Multi-OS & Multi-Arch Releases (`.github/workflows/release.yml`)

Tagging a release (e.g. `git tag v0.1.0 && git push origin v0.1.0`) or running **Actions → Multi-OS Release** builds and publishes SHA-256-verified archives for all 6 targets:

| OS | Architecture | Rust Target | Package |
|---|---|---|---|
| Windows | `x86_64` | `x86_64-pc-windows-msvc` | `PrismLab-windows-x86_64.zip` |
| Windows | `ARM64` | `aarch64-pc-windows-msvc` | `PrismLab-windows-aarch64.zip` |
| macOS | `x86_64` | `x86_64-apple-darwin` | `PrismLab-macos-x86_64.tar.gz` |
| macOS | `ARM64` | `aarch64-apple-darwin` | `PrismLab-macos-aarch64.tar.gz` |
| Linux | `x86_64` | `x86_64-unknown-linux-gnu` | `PrismLab-linux-x86_64.tar.gz` |
| Linux | `ARM64` | `aarch64-unknown-linux-gnu` | `PrismLab-linux-aarch64.tar.gz` |

---

## Development Status

### Shipped on `main`
- **PR #6 / #8:** Clean core build, linked A/V trim/split sync, Inspector `◆/◇` keyframes, audio muxing.
- **PR #10 (`75b2af5`):** SMPTE `01:00:00:00` TC, `29.97` DF, bidirectional scrub reader, `BS.1770-1` meter, FX/node catalogs, Deliver estimator.
- **PR #11 (`a05c130`):** Live `scrub_playhead` in Edit timeline & live `BS.1770-1` readout.
- **PR #12 (`212ba07`):** Studio theme polish, vector badge/transport icons, Cut scrub, Fairlight `Reset LUFS`.
- **PR #13 (`bcdcdba`):** 25 node categories, 19 FX families, searchable 22-FX audio rack, `ADR` drawer.
- **PR #14 (`1208d65`):** Lightweight pure-Rust audio DSP kernels (`apply_studio_audio_fx`).
- **PR #16 (`bba2e58`):** Cut `Quick Export` wiring, accurate dirty `Edited` badge, Edit `01:00:00:00` TC.
- **PR #17 (`dd205ee`):** Color searchable 19-family FX library, pro Primaries bars, Color viewer SMPTE TC.
- **PR #18 (`e2704c6`):** Live OS volume usage % (`GetDiskFreeSpaceExW`), Edit inline `Mixer` drawer, Deliver `RenderMode` toggle, `scripts/package_release.ps1`.

### Planned Next
- Move `fusion_graph` from global app state onto per-clip `Clip` storage with evaluation inside `render_timeline_frame()`.
- Expand scalar `ColorGrade` to per-channel RGBA `[f32; 4]` wheels/bars + secondary controls & live scopes.
- Dedicated pixel kernels for each individual video FX / node family & live process RAM/VRAM telemetry.
- GitHub Releases workflow & in-app update notification.

---

## License

Dual-licensed under **MIT OR Apache-2.0**.
