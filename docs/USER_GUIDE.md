# PrismLab — User Guide

PrismLab is a clean-room, pure-Rust desktop non-linear video editor (`nle-desktop`).

## 1. Quick Start
```powershell
cargo run --package nle-desktop
```
For a faster optimized build:
```powershell
cargo build --release --package nle-desktop
.\target\release\nle-desktop.exe
```

## 2. Project Manager
- Opens centered on startup (`Shift+0` to toggle).
- **Local** tab: create a new project, search, switch Grid/List views, adjust thumbnail zoom, or right-click a card to **Open** or **Delete**.
- **Safe loading**: if a project file fails to load, PrismLab keeps your current project in memory and never overwrites the file on disk.
- **Autosave**: when unsaved changes exist, PrismLab atomically autosaves every 30 seconds to your platform autosave directory.

## 3. Importing Media (Media / Cut / Edit)
- **Drag and drop** files or folders from Windows Explorer onto the PrismLab window.
  - On **Media**, imported files are added to the Media Pool.
  - On **Cut** or **Edit**, imported files are added to the Media Pool **and** placed directly on the timeline (`Video 1` + linked green `Audio 1` clip when audio is present).
- **Path box**: paste a folder path or single file path (including Windows *Copy as path* quotes and non-English characters) and click **Import Folder**.
- Importing runs on a **background thread** with per-file error reporting and no silent 64-file cap.
- **Optional `ffmpeg`/`ffprobe`**: PrismLab checks `PRISMLAB_FFMPEG_DIR`, then next to `nle-desktop.exe`, then `PATH`.
  - On Windows, MP4/MOV H.264/HEVC/AAC files probe, decode, and export using native **Media Foundation (D3D11 DXVA)** even without `ffmpeg`.
  - Still images (`PNG`, `JPG`, `TIFF`, `WebP`, `EXR`, `DPX`) and `.wav` files use in-crate readers.
  - Missing `ffprobe` for unsupported formats reports an explicit error and never creates placeholder clips.

## 4. Offline Media & Relinking
- Missing files show **`[OFFLINE]`** in red inside the Media Pool (hover to see the missing path).
- Point **Media Storage** to the new folder and click **Relink**.

## 5. Workspaces & Shortcuts
| Shortcut | Action |
| :--- | :--- |
| `Shift+0` | Toggle Project Manager |
| `Shift+2..9` | Switch workspace (`Media`, `Cut`, `Edit`, `Compose`, `Color`, `Audio`, `Export`, `Plugins`) |
| `Space` | Play / Pause |
| `J` / `K` / `L` | Shuttle Reverse / Stop / Forward |
| `Left` / `Right` | Step frame backward / forward |
| `Home` / `End` | Jump to timeline start / end |
| `A` / `B` | Select / Blade tool |
| `Ctrl+B` | Split at playhead |
| `Delete` / `Backspace` | Lift / Ripple delete |
| `I` / `O` | Mark In / Mark Out |
| `M` | Add marker at playhead |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `Shift+?` | Toggle Keyboard Shortcuts overlay |

## 6. Exporting (Export / Deliver)
- Default preset is **`MP4 / H264 / 8-bit / 1920 x 1080`** (also supports `MOV`, `MKV`, `MXF`, `PngSequence`, and `Wav`).
- Exports always render from **real project media** (never synthetic test patterns) and apply the project LUT (`project.lut_path`).
- Single-file encodes write to `<name>.prismlab_tmp.<ext>` and rename atomically on completion; failed or cancelled renders clean up the temp file.

## 7. Third-Party Licenses
All crate licenses and optional external tool notes are recorded in [THIRD_PARTY_LICENSES](../THIRD_PARTY_LICENSES).
