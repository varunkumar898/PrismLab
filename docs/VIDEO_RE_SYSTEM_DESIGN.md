# DaVinci Resolve 21.1 → PrismLab (`resolve-rs`) Master Reverse-Engineering & System Design Blueprint

> **Single Canonical Document.** Self-contained specification combining:
> 1. Full 8-page DaVinci Resolve 21 screen-recording analysis (`00:00–04:06`, `1936×1212`, `48 kHz` stereo audio)
> 2. Audio-track scrubbing & bidirectional playback analysis
> 3. Complete code-level gap audit of `resolve-rs` (`crates/nle-core`, `crates/nle-desktop`, `crates/nle-app`)
> 4. Exhaustive FX, Filter, Fusion Node, Fairlight FX, Color, Video Inspector & UI Theme/Icon Catalog (from the 4,351-page Resolve 21.1 manual + recording)
> 5. Copy-pasteable **System Design Implementation Prompt** usable by **any agent without video recognition or extraction access**.
>
> **Epistemic Boundary:** Screen recordings only reveal **frontend UI, state transitions, and observable behavior**. DaVinci Resolve's proprietary internals are **not visible**. Every section distinguishes **Observed (Frontend)** from **Inferred Architecture (Backend)**.

---

## 0. CRITICAL: Dynamic Runtime Data Rule (Never Hardcode Demo Strings!)

When implementing UI readouts from screenshots or recordings, **NEVER hardcode** sample usernames, drive labels, usage percentages, RAM figures, clip filenames, or estimated file sizes as static strings:

| UI Element | Example Seen in Recording (Placeholder Only) | Required Runtime Source |
|---|---|---|
| OS User Folder | `<USER_HOME>\Videos` (never hardcode a username!) | Dynamic OS home/videos folder (`dirs::video_dir()` / `USERPROFILE` / `HOME`) |
| OS Volume Label & Usage | `<Volume Label> (<Mount>) (Usage: <XX>%)` | Live OS volume enumeration + `statvfs` / Win32 `GetDiskFreeSpaceExW` |
| RAM / VRAM Readout | `<XX>% - <YYYY> MB` | Live process/system memory query (refreshed every 1–2s off UI thread) |
| Active Clip Name & Specs | `<clip_name> · <codec> · <W×H> · <fps> · <SR> · <Ch>` | Probed `MediaAsset` metadata (`nle-core`) |
| Estimated Export Size | `<size> MB/GB` | Live formula: `(video_bps + audio_bps) * duration_secs / 8` |
| Timeline Start Timecode | `01:00:00:00` (configurable default) | `Project`/`Timeline` `start_tc_hour` setting (`DEFAULT_TIMELINE_START_HOUR = 1`) |

---

## 1. Recording, Sample Media & Bidirectional Audio Evidence

| Property | Value |
|---|---|
| Recording | `1936×1212`, `00:04:06.48` (246.5 s), H.264 + AAC `48000 Hz` stereo |
| Keyframe Extraction | 247 frames @ 1 fps, 55 visually distinct keyframes (MAD ≥ 2.2), 4 contact sheets |
| Sample Clip Profile (dynamic in app) | Portrait H.264 High L3.1 (`478×850`), `29.970 fps`, `8-bit`, `Progressive`, `Rec.709 (Scene)`, AAC `48 kHz` stereo, `266 frames` (`00:00:08:26`) |
| Timeline Default Start | `01:00:00:00` (standard SMPTE 1-hour start timecode) |

### 1.1 Audio Activity & Bidirectional Scrubbing (`48 kHz` stereo analysis)

Analyzing 1-second RMS windows (`> -45 dBFS`) confirms **8 active audio seconds across 5 bursts** — all inside the **Cut page** during forward/reverse playback and playhead scrubbing:

| Timestamp | Max RMS (dBFS) | Peak | Observed Action |
|---|---|---|---|
| `01:00` | `-39.6` | `0.06` | Initial Cut playback (right-side stereo meters pulse green) |
| `01:06–01:07` | `-39.1` | `0.05` | Forward/reverse playhead scrubbing before split |
| `01:11–01:12` | `-37.9` | `0.06` | Playback right after splitting `01:01` + `07:25` |
| `01:34` | `-34.6` | `0.15` | Loudest burst — active bidirectional timeline scrubbing |
| `01:39–01:40` | `-39.0` | `0.07` | Final forward/reverse audio scrub & meter verification |

**Required Backend Architecture for Bidirectional Audio Scrubbing:**
- Cache decoded `f32` stereo PCM per clip for instant random-access forward **and reverse** reads.
- Compute playhead velocity `rate = clamp((dx_frames / fps) / dt, -8.0, +8.0)` on every drag/scrub delta.
- Emit `20–40 ms` Hann-windowed audio grains (reversed when `rate < 0`, resampled by `|rate|`, faded to zero when `rate == 0`) directly into the `waveOut`/WASAPI audio ring buffer AND live stereo peak meters (`0` to `-50 dB`).
- Share the exact same reader for **J / K / L** shuttle playback (`-4x`, `-2x`, `-1x`, `0`, `+1x`, `+2x`, `+4x`).

---

## 2. Chronological Frontend Walkthrough (All 8 Pages)

| Timestamp | Page | Observed User Actions & UI States |
|---|---|---|
| `00:00–00:36` | **Media** | `Media Storage` with dynamic OS volume tree & usage %, folder browser, source viewer (`Fit`, timecode, transport), `Master` bin (`Timeline 1` red check-mark badge = active timeline; clip music-note badge = embedded audio), `Inspector` toggle (`Nothing to inspect` when unselected), `Embedded Audio` (`Meters` 1–16 + `Monitor`, `Waveform`). |
| `00:37–00:54` | **Photo** | `Photo Album`, `Photos`, `Favorites`, `Search`, `Create an Album`, `Quick Export`, `Metadata`, `Inspector`. |
| `00:55–01:55` | **Cut** | Dual timeline (upper **overview strip** + lower **zoomed filmstrip**). Splits clip (`08:26`) at `01:01` → **`01:01` head** + **`07:25` tail** (`01:01 + 07:25 = 08:26`). Drags head **up to `V2`/`A2`** leaving a `01:01` gap on `V1`/`A1`. Plays/scrubs forward & reverse with live green meters. Toggles `Cue / Record / Stop` voiceover strip below viewer. Lower `Parameters / Keyframes` tray. |
| `01:56–02:45` | **Edit** | Inline `Mixer` drawer (`A1`, `A2`, `Bus1`, `FX/DY/EQ`, `S/M`, dB faders). **Chain-link icon** on linked blue `V1` + green `A1` clips; **FX sparkle badge** for attached Fusion graph. `Inspector → Video` (all 9 panels listed in §4.4). Lower-left `Keyframes` tray synchronized to timeline playhead. |
| `02:46–03:02` | **Fusion** | `Clips` strip (`01 V1`, `02 V1`), `Effects → Tools` (`Light`, `Material`, `Deep Pixel`), `Nodes` editor (`MediaIn → FileLUT1 → MediaOut1`), `Metadata → Clip Details`, dual viewer (`Fit`, `100%`), transport bar, live RAM/VRAM readout (`<XX>% - <YYYY> MB`). |
| `03:03–03:13` | **Color** | `Primaries - Color Bars` (RGBA `Lift/Gamma/Gain/Offset` + `Temp/Tint/Contrast/Pivot/Mid/Detail/Color Boost/Shadows/Highlights/Saturation/Hue/Lum Mix`), `Keyframes` (`Master`, `Corrector 1`, `Sizing`). |
| `03:14–03:57` | **Fairlight** | `Audio FX → Fairlight FX` (all 22 FX listed in §4.3). Top bar: 16-ch meters + `Bus 1` + `Control Room` (`TP`) + **`Loudness BS.1770-1 (LU)`** (`Short`, `Short Max`, `Range`, `Integrated`, `Pause`/`Reset`) + `Bus 1 → Auto` + `DIM`. Mixer: `Input`, `Track FX (Dial Lev)`, reorderable **`Order: FX DY EQ`**, `Effects +`, `Effects In`, mini `Dynamics` & `EQ` curves, `R/S/M`, faders. `ADR` drawer (`List / Record / Setup`, `Cue ID`, `Character`, `New Cue`). |
| `03:58–04:06` | **Deliver** | `Custom Export`, `IN` / `OUT` / `DURATION`, `Render: Single clip | Individual clips`, `Video | Audio | File` tabs, `Format`, `Codec`, `Encoder: Auto`, `Network Optimization`, `Resolution`, `Frame rate`, `Chapters from Markers`, `Key Frames`, `Frame reordering`, `Rate Control`, `Quality`, **live `Estimated File Size`**, `Add to Render Queue`, `Render All`. |

---

## 3. Inferred Backend Architecture

```mermaid
flowchart TD
    UI["nle-desktop (eframe/egui) — 8 Pages + Drawers"]
    SNAP["Immutable Arc<Project> Snapshot + Event Bus"]
    CMD["Atomic Undoable Command Engine"]
    TIME["Integer-Frame + Rational FPS Timecode Model (01:00:00:00)"]
    MEDIA["Media Pipeline (Probe, Decode, Proxy, Thumbs, PCM Peak/Scrub Cache)"]
    RENDER["Unified render_timeline_frame() (Viewer == Export)"]
    AUDIO["Fairlight Engine (FX -> DY -> EQ -> Bus1 -> Master + BS.1770-1 + Scrub)"]
    EXPORT["Render Queue (Single / Individual Clips + Live Size Estimator + Mux)"]

    UI --> CMD
    CMD --> TIME
    TIME --> SNAP
    SNAP --> UI
    MEDIA --> RENDER
    MEDIA --> AUDIO
    TIME --> RENDER
    RENDER --> UI
    RENDER --> EXPORT
    AUDIO --> UI
    AUDIO --> EXPORT
```

---

## 4. Complete FX, Filters, Tools & UI Catalog (Zero Gaps)

### 4.1 Resolve FX Filter Categories (19 families from `14_resolve_fx_overview.md`)
- [ ] **Resolve FX Blur**
- [ ] **Resolve FX Color**
- [ ] **Resolve FX False Color Camera preset and legend**
- [ ] **Resolve FX False Color thermal creative preset and legend**
- [ ] **Resolve FX Film Emulation**
- [ ] **Resolve FX Generate**
- [ ] **Resolve FX Key**
- [ ] **Resolve FX Light**
- [ ] **Resolve FX OpenColorIO**
- [ ] **Resolve FX Overview**
- [ ] **Resolve FX Refine**
- [ ] **Resolve FX Revival**
- [ ] **Resolve FX Sharpen**
- [ ] **Resolve FX Stylize**
- [ ] **Resolve FX Temporal**
- [ ] **Resolve FX Texture**
- [ ] **Resolve FX Transform**
- [ ] **Resolve FX Transform Interactive-Canvas mode**
- [ ] **Resolve FX Warp**

### 4.2 Fusion Page Node Categories (25 groups from `11_fusion_page_effects.md`)
- [ ] Blur Nodes
- [ ] Color Nodes
- [ ] Common Settings tab in Deep Pixel Nodes
- [ ] Composite Nodes
- [ ] Deep Image Nodes
- [ ] Deep Pixel Nodes
- [ ] Effect Nodes
- [ ] Film Nodes
- [ ] Filter Nodes
- [ ] Flow Nodes
- [ ] Generator Nodes
- [ ] Krokodove Nodes
- [ ] LUT Nodes
- [ ] Layer Nodes
- [ ] Mask Nodes
- [ ] Matte Nodes
- [ ] Metadata Nodes
- [ ] Particle Nodes
- [ ] Position Nodes
- [ ] Shape Nodes
- [ ] Stereo Nodes
- [ ] Tracking Nodes
- [ ] Transform Nodes
- [ ] USD Nodes
- [ ] Warp Nodes

### 4.3 Fairlight Audio FX (all 22 verified from video `03:14–03:57`)
- [ ] Echo
- [ ] Fairlight EQ
- [ ] Flanger
- [ ] Foley Sampler
- [ ] Frequency Analyzer
- [ ] Gain
- [ ] LFE Filter
- [ ] Limiter
- [ ] Loudness Meter
- [ ] Meter
- [ ] Modulation
- [ ] Monitor
- [ ] Multiband Compressor
- [ ] Noise Reduction
- [ ] Phase Meter
- [ ] Pitch
- [ ] Reverb
- [ ] Soft Clipper
- [ ] Stereo Fixer
- [ ] Stereo Width
- [ ] Surround Analyzer
- [ ] Vocal Channel

### 4.4 Video Inspector Filters & Processing Panels (all 9 from video `02:20–02:45`)
- [ ] Transform (Zoom X/Y, Position X/Y, Rotation Angle, Anchor Point X/Y, Pitch, Yaw, Flip H/V)
- [ ] Cropping (Crop Left/Right/Top/Bottom, Softness, Retain Image Position)
- [ ] Dynamic Zoom (Ease, Swap, Viewer overlay)
- [ ] Composite (Composite Mode blend modes, Opacity)
- [ ] Speed Change (Speed %, Reverse Speed, Freeze Frame, Ripple Sequence, Pitch Correction)
- [ ] Stabilization (Perspective / Similarity / Translation, Camera Lock, Smooth, Strength, Zoom)
- [ ] Lens Correction (Distortion, Analyze)
- [ ] Retime and Scaling (Retime Process, Motion Estimation, Scaling, Resize Filter)
- [ ] AI Super Scale (2x / 3x / 4x Enhanced, Sharpness, Noise Reduction)

### 4.5 Color Page Controls (from video `03:03–03:13`)
- [ ] Primaries - Color Bars (Lift RGBA, Gamma RGBA, Gain RGBA, Offset RGBA)
- [ ] Primary Adjustments (Temp, Tint, Contrast, Pivot, Mid/Detail, Color Boost, Shadows, Highlights, Saturation, Hue, Lum Mix)
- [ ] Color Keyframes Panel (Filter: All, Tracks: Master, Corrector 1, Sizing)

### 4.6 UI Theme, Icons & Dynamic Visual States (17+ parity cues)
- [ ] Dark Resolve 21 design tokens (chrome, panel headers, recessed wells, hairlines, semantic orange/red/blue/green accents)
- [ ] Bottom 8-page dock icons (Media, Photo, Cut, Edit, Fusion, Color, Fairlight, Deliver) + Home + Gear
- [ ] Media Pool badges: active timeline red check-mark, embedded audio music-note, FX sparkle badge, chain-link A/V badge, red "used" underline (`Project::usage_count_for_asset`), offline badge
- [ ] Transport icons across all viewers: Mark In/Out, Jump Start, Prev Frame, Stop, Play, Next/Fast-Fwd, Loop, Jump End, Mute
- [ ] **Dynamic** OS volume label & usage readout (`<Volume Label> (<Mount>) (Usage: <XX>%)` — **never hardcoded**)
- [ ] **Dynamic** RAM/VRAM usage readout (`<XX>% - <YYYY> MB` — **never hardcoded**)
- [ ] Live stereo + 16-ch + Bus1 + Control Room + `BS.1770-1` loudness meters (active on playback **and** bidirectional scrub)
- [ ] Edit/Cut/Fairlight tool toggles: Selection, Trim Edit, Dynamic Trim, Blade, Snapping, Linked Selection, Lock, Flags/Markers, Zoom
- [ ] Inline Edit `Mixer` drawer, Cut `Cue / Record / Stop` VO bar, Fairlight reorderable `Order: FX DY EQ` + `ADR` drawer, Deliver live `Estimated File Size`

---

## 5. Verified Code-Level Gap Audit (`resolve-rs` Top-to-Bottom)

| Subsystem | PrismLab Location | Status | Notes / Remaining Gap |
|---|---|---|---|
| **Timecode (01:00:00:00 & 29.97 DF)** | `crates/nle-core/src/model.rs` | **Phase 1 Done ✅** | Added `DEFAULT_TIMELINE_START_HOUR`, `format_timeline_frames`, `format_drop_frame_2997`, `usage_count_for_asset` (19/19 `model` tests passing, `cargo check --workspace` clean). Next: wire into UI rulers/displays. |
| **Color Grade Model** | `crates/nle-core/src/model.rs:109–117` | Gap | Scalar `f32` only — upgrade to RGBA `[f32; 4]` bars + `temp`, `tint`, `pivot`, `mid_detail`, `color_boost`, `shadows`, `highlights`, `hue`, `lum_mix`. |
| **Clip Transform Model** | `crates/nle-core/src/model.rs:133–146` | Gap | Missing `anchor_x/y`, `pitch`, `yaw`, `flip_h/v`, `crop_softness`, `composite_mode`, `dynamic_zoom`, `pan`. |
| **Linked A/V Selection** | `crates/nle-core/src/engine.rs:122, 1415–1460` | Partial | `linked_clip_id` exists in `trim_clip`; add chain-link UI badge & verify atomic cross-track drag (`V1→V2` + `A1→A2`). |
| **Bidirectional Audio Scrubbing** | `crates/nle-core/src/engine.rs:2706–2782`, `win_audio.rs` | Gap | `Action::Shuttle*` updates `shuttle_speed`; add random-access PCM cache + Hann-windowed `rate ∈ [-8, +8]` scrubber + meter feed. |
| **Fairlight Loudness (`BS.1770-1`)** | `crates/nle-desktop/src/fairlight_page.rs:84, 123–141` | Gap | Only prints peak `dBFS` when `snap.playing == true` (`— dBFS` on scrub/pause); implement real K-weighted `Short / Short Max / Range / Integrated / TP`. |
| **Per-Clip Fusion `ExecGraph`** | `crates/nle-desktop/src/main.rs:67, 97`, `nodes.rs:149` | Gap | Currently a **single global** `fusion_graph`; move `Option<ExecGraph>` onto `Clip`, evaluate inside `render_timeline_frame()`, show FX badge. |
| **Dynamic OS Volume / RAM Readouts** | `crates/nle-desktop/src/media_page.rs`, `fusion_page.rs` | Gap | Query live OS volume names/free %, user home dir, and process RAM dynamically — **zero hardcoded usernames or demo strings**. |
| **Edit Mixer Drawer & Fairlight FX Chain** | `edit_page.rs`, `fairlight_page.rs`, `audio.rs` | Gap | Add shared Mixer strip drawer on Edit page, reorderable `[FX, DY, EQ]` signal chain, `Bus1` routing, `ADR` cue model. |
| **Deliver Queue & Live Size Estimator** | `deliver_page.rs:378`, `export.rs` | Gap | Add `RenderMode::Individual`, bitrate-based live size estimator, and full audio muxing on all encoder paths. |

---

## 6. Ready-to-Use System Design Prompt (Copy to Any Agent)

```markdown
You are implementing industrial-grade NLE engine & UI features in PrismLab (`resolve-rs`:
`crates/nle-core`, `crates/nle-desktop`, `crates/nle-app`).

Single source of truth: `docs/VIDEO_RE_SYSTEM_DESIGN.md` (no video access needed).

Hard Architectural Constraints:
1. NEVER hardcode sample usernames, drive labels, usage %, RAM numbers, clip names, or file sizes. Always query live OS/runtime APIs (`dirs::video_dir()`, OS volume stats, process memory, probed `MediaAsset`, live bitrate estimator).
2. Integer-frame timebase (`i64` frames + `RationalFps`). Default timeline start TC = `01:00:00:00` (`DEFAULT_TIMELINE_START_HOUR = 1`, `format_drop_frame_2997` already implemented in `model.rs`).
3. Single `render_timeline_frame()` pipeline for BOTH viewer preview and Deliver export.
4. Every mutation is an atomic, undoable `Command` (no silent partial edits, no UI-only phantom state).
5. Linked A/V clips (`linked_clip_id`) split, drag, trim, and move atomically when `linked_selection` is enabled, displaying a chain-link badge.
6. Per-clip `ExecGraph` (Fusion/Color nodes) persists on `Clip`, displays an FX sparkle badge when non-identity, and executes inside `render_timeline_frame()`.
7. Track audio flows through a reorderable `[FX, DY, EQ]` chain into `Bus1` -> Master, feeding lock-free `BS.1770-1` meters (`Short`, `Short Max`, `Range`, `Integrated`, `True Peak`).
8. Bidirectional Audio Scrubbing: dragging the playhead forward OR backward (and J/K/L shuttle) outputs live Hann-windowed PCM audio (`rate ∈ [-8, +8]`) and drives stereo peak meters immediately.
9. Keep `unsafe_code = "deny"` outside `crates/nle-core/src/native/*`. All probing, decoding, thumbnailing, loudness, and export run on bounded worker threads.

Phases (verify `cargo test` & `cargo check --workspace` after each phase):
- Phase 1 (Core Done ✅): SMPTE `01:00:00:00` + `29.97` DF + `usage_count_for_asset`. Wire into UI displays/rulers & badges next.
- Phase 2: Synchronized single `playhead_frame` across Cut/Edit/Color/Fairlight + bidirectional PCM audio grain scrubber + dynamic OS volume/RAM readouts.
- Phase 3: Per-clip `ExecGraph` persistence + `FileLUT1` node + FX badge + viewer/export parity test.
- Phase 4: RGBA `ColorGrade` bars + missing `ClipTransform` fields + reorderable `[FX, DY, EQ]` chain + `BS.1770-1` loudness + `ADR` cues + Edit Mixer drawer.
- Phase 5: Deliver `Single | Individual clips` queue expansion + live file-size estimator + full audio muxing + incremental Resolve FX / Fusion / Fairlight FX catalog parity (§4).
```
