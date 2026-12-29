# Chapter 1: Global Controls (from PHASE3_UI_AUDIT.md)

| ID | Control / Item | Status | Notes |
|---|---|---|---|
| G1 | Drag & drop files/folders | works | Imports on background thread; appends to timeline on Cut/Edit |
| G2 | Top menu bar (File–Help, 13 menus) | partial | Project save/export, undo/redo, trim, split, mark, transport, page switch, reset UI work; secondary presets/dialogs remain stubs |
| G3 | Bottom page bar (Media–Plugins) | works | Switches pages (Shift+2..9) |
| G4 | Shortcuts (Space, J/K/L, A/B, I/O, Ctrl+B, Ctrl+Z/Y, Delete, Backspace, Arrows, Home/End, M, Q) | works | Wired through `resolve_shortcut` in `nle-core/src/shortcuts.rs` |
| G5 | Periodic autosave | works | Atomic autosave every 30 s when dirty (`paths::autosave_dir()`) |
| G6 | Project Manager | Local grid/list, zoom, search, create, open, delete | works | Failed open keeps current project & never overwrites disk file |
| G7 | Project Manager | Network / Cloud tabs, Export / Import footer | dead | Layout rendered; backends deferred to later roadmap steps |
| G8 | Media | Media Storage path box + Import Folder (quoted / Unicode) | works | Background import, no silent 64-file cap, per-file errors |
| G9 | Media | Viewer (selected pool clip, native aspect) | works | Shows `Source frame N`; honest error when undecodable |
| G10 | Media | Pool table + `[OFFLINE]` badge + **Relink** | works | Searches selected Media Storage folder |
| G11 | Media | Embedded Audio Meters / Waveform | works | Live real PCM `meter_levels` & `waveform_samples` |
| G12 | Media | Clone Tool / Capture | dead | Labels only |

## Cut Area Controls

| ID | Control / Item | Status | Notes |
|---|---|---|---|
| C1 | Viewer (timeline output, native aspect) | works | Live `engine.preview_frame(pw, ph)` |
| C3 | Monitor Meter rail | works | Uses live `snap.meter_levels` |
| C2a | Cut page Sync Bin | partial | Placeholder; drag-and-drop from Media Storage |
| C2b | Cut page Import button | partial | Placeholder; use Media page for importing |

## Edit Area Controls

| ID | Control / Item | Status | Notes |
|---|---|---|---|
| E1 | Viewer (timeline output, native aspect) | works | Live `engine.preview_frame(pw, ph)` |
| E2 | Filmstrip video thumbnails + green linked audio waveform | works | Auto-links V1 + A1 on append; real decoded pixels & PCM peaks |
| E3 | Timeline ruler scrub, click-to-select clip, Split/Marker/In/Out | works | Live updates viewer |
| E4 | Inspector: Trim L/R, Contrast/Sat/Gain, Transform (Pos/Scale/Rot/Crop/Opacity/Speed/Volume) | works | All undoable on `EditorEngine` |
| E5 | Quick Export, Sound Library, Index | dead | Layout only; export handled on Export page |
| E5a | Quick Export opens Deliver page | works | Via Action::SwitchPage |
| E5b | Sound Library panel | partial | Expanded from "Local SFX Library" |
| E5c | Index panel | partial | Expanded from "Tracks, Markers, Flags" |

## Color Area Controls

| ID | Control / Item | Status | Notes |
|---|---|---|---|
| Cl1 | Wheels, sliders, node graph UI | partial | Updates `clip.grade`; full node-graph execution in Phase 4 |
| Cl1a | Color Wheels (Primaries/Log) with all controls | partial | Updates `clip.grade`; incomplete DSP |
| Cl1b | Node graph full execution | partial | Phase 4 enhancement |
| Cl1c | Scopes (waveform, parade, vectorscope, histogram) | partial | Partial scope updates |
| Cl1d | Effects library (19 effects) | partial | UI present, DSP in Phase 4 |
| Cl1d1 | Box Blur, CineFocus, Directional Blur, Gaussian Blur, Lens Blur, Mosaic Blur, Radial Blur, Zoom Blur | partial | UI present |
| Cl2 | Keyframes panel on Color page | partial | Keyframe UI exists |

## Fairlight Area Controls

| ID | Control / Item | Status | Notes |
|---|---|---|---|
| F1 | Mixer / track controls | partial | Real audio engine exists; full DSP/fader UI wiring in Phase 5 |
| F1a | Mixer strips A1, Bus1 | partial | Mixer UI present |
| F2 | Meters (multi-channel) | partial | Partial meter implementation |
| F2a | Loudness BS.1770-1 LU | partial | Partial LU metering |
| F3 | Bus 1, Control Room | partial | Partial implementation |
| F4 | Loudness BS.1770-1 Short/Short Max/Range/Integrated | partial | Partial implementation |
| F5 | Recording, Monitoring, Bounce and stems | partial | Phase 5 enhancement |
| F5a | ADR (Automated Dialogue Replacement) | skipped | Later approval needed |
| F6 | Sound Library full | partial | Exists but limited |
| F7 | Recording full | partial | Phase 5 |
| F8 | Sound Library full with all categories | partial | Phase 5 |

## Deliver/Export Area Controls

| ID | Control / Item | Status | Notes |
|---|---|---|---|
| D1 | Render queue / PNG sequence / FFmpeg / WMF | partial | Core queue works; full graph+audio+LUT parity in Phase 6 |
| D1a | Render Settings tabs (Video, Audio, File) | partial | UI present |
| D1b | Render All function | partial | Core queue works |
| D1c | Full graph+audio+LUT parity | partial | Phase 6 enhancement |
| D2 | Project export and import | partial | Basic project export/import |
| D2a | Timeline interchange formats | partial | Limited |

## Plugins Area Controls

| ID | Control / Item | Status | Notes |
|---|---|---|---|
| P1 | Plugin discovery, enable/disable, error log | partial | Isolated worker protocol works; native OpenFX/VST3 deferred |
| P1a | Native OpenFX support | skipped | Later |
| P1b | VST3 support | skipped | Later |

---
*Source: PHASE3_UI_AUDIT.md — Honest snapshot of PrismLab desktop controls at Phase 3 completion.*