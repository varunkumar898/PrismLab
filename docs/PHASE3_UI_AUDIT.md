# Phase 3, Task 3.1 — UI Control, Menu & Shortcut Audit

Honest snapshot of PrismLab desktop controls (`crates/nle-desktop/src/*.rs`) at Phase 3 completion.

| Area | Control / Item | Status | Notes |
| :--- | :--- | :--- | :--- |
| **Global** | Drag & drop files/folders | works | Imports on background thread; appends to timeline on Cut/Edit |
| **Global** | Top menu bar (File–Help, 13 menus) | partial | Project save/export, undo/redo, trim, split, mark, transport, page switch, reset UI work; secondary presets/dialogs remain stubs |
| **Global** | Bottom page bar (`Media`–`Plugins`) | works | Switches pages (`Shift+2..9`) |
| **Global** | Shortcuts (`Space`, `J/K/L`, `A/B`, `I/O`, `Ctrl+B`, `Ctrl+Z/Y`, `Delete`, `Backspace`, `Arrows`, `Home/End`, `M`, `Q`) | works | Wired through `resolve_shortcut` in `nle-core/src/shortcuts.rs` |
| **Global** | Periodic autosave | works | Atomic autosave every 30 s when dirty (`paths::autosave_dir()`) |
| **Project Manager** | Local grid/list, zoom, search, create, open, delete | works | Failed open keeps current project & never overwrites disk file |
| **Project Manager** | Network / Cloud tabs, Export / Import footer | dead | Layout rendered; backends deferred to later roadmap steps |
| **Media** | Media Storage path box + Import Folder (quoted / Unicode) | works | Background import, no silent 64-file cap, per-file errors |
| **Media** | Viewer (selected pool clip, native aspect) | works | Shows `Source frame N`; honest error when undecodable |
| **Media** | Pool table + `[OFFLINE]` badge + **Relink** | works | Searches selected Media Storage folder |
| **Media** | Embedded Audio Meters / Waveform | works | Live real PCM `meter_levels` & `waveform_samples` |
| **Media** | Clone Tool / Capture | dead | Labels only |
| **Cut** | Viewer (timeline output, native aspect) | works | Live `engine.preview_frame(pw, ph)` |
| **Cut** | Media Pool Add, Dual timeline scrub, Split/Marker/Transport | works | Uses shared engine |
| **Cut** | Monitor Meter rail | works | Uses live `snap.meter_levels` |
| **Cut** | Import button, Sync Bin | partial | Import button is placeholder (use drag-and-drop or Media page) |
| **Edit** | Viewer (timeline output, native aspect) | works | Live `engine.preview_frame(pw, ph)` |
| **Edit** | Filmstrip video thumbnails + green linked audio waveform | works | Auto-links V1 + A1 on append; real decoded pixels & PCM peaks |
| **Edit** | Timeline ruler scrub, click-to-select clip, Split/Marker/In/Out | works | Live updates viewer |
| **Edit** | Inspector: Trim L/R, Contrast/Sat/Gain, Transform (Pos/Scale/Rot/Crop/Opacity/Speed/Volume) | works | All undoable on `EditorEngine` |
| **Edit** | Quick Export, Sound Library, Index | dead | Layout only; export handled on Export page |
| **Color** | Wheels, sliders, node graph UI | partial | Updates `clip.grade`; full node-graph execution in Phase 4 |
| **Fairlight** | Mixer / track controls | partial | Real audio engine exists; full DSP/fader UI wiring in Phase 5 |
| **Deliver / Export** | Render queue / PNG sequence / FFmpeg / WMF | partial | Core queue works; full graph+audio+LUT parity in Phase 6 |
| **Plugins** | Plugin discovery, enable/disable, error log | partial | Isolated worker protocol works; native OpenFX/VST3 deferred |
