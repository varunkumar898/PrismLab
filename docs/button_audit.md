# PrismLab Button & Control Audit (Task 0.1)

> Generated directly from `crates/nle-desktop/src/*.rs` and `crates/nle-core/src/shortcuts.rs` on `main` (`79cf0cc`).
> No application code was modified during this audit.

## Status Key
- **Working**: Control performs real backend/UI work matching its label/tooltip.
- **Partial**: Control responds or changes local state, but is missing key backend integration, uses incomplete logic, or only affects a subset of what its label promises.
- **Dead**: Control is rendered as a non-interactive label, `let _ = ui.button(...)`, empty click handler, or disabled stub that does nothing.

---

## Summary by Area
| Area | File | Working | Partial | Dead | Notes |
|---|---|---|---|---|---|
| Project Manager (Intro Modal) | `project_manager.rs` | 15 | 4 | 2 | Local CRUD/open works; Network & Cloud direct OAuth/S3 are honestly stubbed; Footer `Export`/`Import` are dead. |
| Top Menu Bar (13 menus) | `menus.rs` | 34 | 2 | 56 | Core Edit/Trim/Mark/Playback/Workspace wired; many submenus remain disabled placeholders. |
| Bottom Page Bar & Global Modals | `main.rs` | 10 | 0 | 0 | All 8 page tabs + shortcut modal + drop zone wired. |
| Media Page | `media_page.rs` | 14 | 5 | 4 | Background folder import, real clip preview, offline relink, real meters/waveform; Bins/Clone/Capture/Smart Bins are static. |
| Cut Page | `cut_page.rs` | 16 | 7 | 7 | Dual timeline scrub, real preview, smart edit buttons; `Import`/`Quick Export`/`Full Screen`/left tab items are stubbed. |
| Edit Page | `edit_page.rs` | 24 | 7 | 8 | Multi-track `+V`/`+A`, L/M toggles, snap, link, drag-move, grade+transform sliders; Inspector tabs `Audio/FX/Trans/Image/File` all show Video controls; `Mixer`/`Metadata`/`Quick Export` toggles do not render panels. |
| Fusion (Compose) Page | `fusion_page.rs` | 13 | 4 | 8 | Interactive draggable node graph with `ExecGraph` preview; `Metadata`/`Keyframes`/`Spline`/`Templates`/`LUTs`/`Modifiers` are static/dead; graph does not drive timeline/export yet. |
| Color Page | `color_page.rs` | 14 | 5 | 10 | Real grade bars/wheels, LUT load/clear, working space, live RGB parade scope; `Gallery`/`LUTs`/`Media Pool`/`Clips`/`Lightbox`/`Timeline`/FX list/`Keyframes` are static/dead. |
| Fairlight (Audio) Page | `fairlight_page.rs` | 8 | 2 | 8 | Real PCM waveforms, live dBFS meter scaled by `master_db`, mute, transport; `master_db` does not affect audio output device or export; toolbar tabs are dead. |
| Deliver (Export) Page | `deliver_page.rs` | 10 | 3 | 5 | Real bounded render queue with `WmfEncoder`/`FfmpegEncoder`/PNG fallback, cancel, atomic temp output; `Audio`/`File` tabs static, `Tape`/`Clips` dead, audio not muxed into video export. |
| Plugins & Ecosystem Page | `plugins_page.rs` | 22 | 1 | 0 | All 5 tabs (Plugins, Asset Library, Captions & Titles, Interchange, Licensing) are wired to `nle-core`. `Export AAF` honestly reports unsupported. |
| Keyboard Shortcuts | `shortcuts.rs` + `main.rs` | 23 | 0 | 2 | 23 catalog shortcuts dispatched; `Ctrl+S`/`Ctrl+Shift+S`/`Ctrl+E`/`Ctrl+C`/`Ctrl+V`/`Ctrl+X`/`F9`/`F10`/`N`/`Ctrl+Shift+L` shown in menus are not in `resolve_shortcut`. |

---

## 1. Project Manager (`project_manager.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Project Manager | `×` button | Close modal | Sets `state.open = false`, emits `PmAction::Close` | Working |
| Project Manager | `Local` tab | Show local projects | Switches to `PmLibraryTab::Local` | Working |
| Project Manager | `Network` tab | Connect to collab server | Shows Network host URL/name/token form | Partial |
| Project Manager | `Cloud` tab | Browse cloud project stores | Shows Local/Synced Folder scanner (real) + honest notices for Google Drive/OneDrive/S3 | Partial |
| Project Manager | `Search...` input | Filter projects by name | Filters local project list case-insensitively | Working |
| Project Manager | `List` / `Grid` toggles | Switch view layout | Switches `state.grid_view` | Working |
| Project Manager | Thumbnail zoom slider | Resize project cards | Scales `card_w`/`card_h` via `state.card_zoom` | Working |
| Project Manager | `New Project` card (click) | Begin naming a new project | Shows name input in footer | Working |
| Project Manager | `New Project` card (double-click) | Create and open project | Calls `create_project`, saves `.plp.json` atomically, opens | Working |
| Project Manager | Project card (click) | Select project | Sets `state.selected_idx` | Working |
| Project Manager | Project card (double-click) | Open selected project | Loads `.plp.json` via `engine.load_project_from_file` (preserves open project on error) | Working |
| Project Manager | Project card right-click → `Open` | Open project | Emits `PmAction::OpenProject` | Working |
| Project Manager | Project card right-click → `Delete` | Remove project from index | Removes from `state.projects` and saves index (keeps file on disk) | Working |
| Project Manager | List row `Open` / `Delete` | Open / remove entry | Same as card context menu | Working |
| Project Manager | Footer `Export` button | Export `.plp.json` | `let _ = ui.button("Export")` — no handler | Dead |
| Project Manager | Footer `Import` button | Import `.plp.json` | `let _ = ui.button("Import")` — no handler | Dead |
| Project Manager | Footer `New Project` button | Create & open project | Creates atomic `.plp.json` and opens | Working |
| Project Manager | Footer `Open` button | Open selected project | Enabled when selected; emits `PmAction::OpenProject` | Working |
| Project Manager | Network `Connect to Host` | Connect to `prismlab-server` | Validates URL/token; honestly reports server not started | Partial |
| Project Manager | Cloud `Scan Folder` / `Open` | Scan synced folder & open `.json` | Scans directory and opens selected project | Working |
| Project Manager | Cloud `Google Drive` / `OneDrive` / `S3` | Direct OAuth/S3 sync | Shows honest "not connected yet" message; S3 inputs stored in memory only | Partial |

---

## 2. Bottom Page Bar & Global (`main.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Global | Drag-and-drop files/folders onto window | Import in background; append on Cut/Edit | Calls `engine.start_import_folder` / `start_import_paths` on worker thread | Working |
| Global | Bottom tab `Media` | Switch to Media page | Dispatches `Action::SwitchPage { page: Page::Media }` | Working |
| Global | Bottom tab `Cut` | Switch to Cut page | Dispatches `Action::SwitchPage { page: Page::Cut }` | Working |
| Global | Bottom tab `Edit` | Switch to Edit page | Dispatches `Action::SwitchPage { page: Page::Edit }` | Working |
| Global | Bottom tab `Fusion` | Switch to Fusion page | Dispatches `Action::SwitchPage { page: Page::Fusion }` | Working |
| Global | Bottom tab `Color` | Switch to Color page | Dispatches `Action::SwitchPage { page: Page::Color }` | Working |
| Global | Bottom tab `Fairlight` | Switch to Fairlight page | Dispatches `Action::SwitchPage { page: Page::Fairlight }` | Working |
| Global | Bottom tab `Deliver` | Switch to Deliver page | Dispatches `Action::SwitchPage { page: Page::Deliver }` | Working |
| Global | Bottom tab `Plugins` | Switch to Plugins page | Dispatches `Action::SwitchPage { page: Page::Plugins }` | Working |
| Global | `Keyboard Shortcuts` modal (`Shift+?`) | Display shortcut catalog | Shows full `shortcut_catalog()` table | Working |

---

## 3. Top Menu Bar (`menus.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Menu: File | `New Project...` | Open Project Manager / create project | Opens Project Manager modal | Working |
| Menu: File | `Open Recent Project` | Open recent projects submenu | Disabled (`enabled=false`) | Dead |
| Menu: File | `New Bin` / `New Smart Bin...` | Create Media Pool bin | Disabled | Dead |
| Menu: File | `New Timeline...` / `Close Timeline` | Multi-timeline create/close | Disabled | Dead |
| Menu: File | `Close Project` | Close active project / app | Sends `ViewportCommand::Close` | Working |
| Menu: File | `Save Project` (`Ctrl+S`) | Save active project atomically | Writes `project_export.json` in CWD (not active project path) | Partial |
| Menu: File | `Save Project As...` (`Ctrl+Shift+S`) | Save copy with file picker | Writes hardcoded `project_export_copy.json` in CWD | Partial |
| Menu: File | `Create Timeline Backup...` / `Revert to Last Saved...` | Backup / revert project | Disabled | Dead |
| Menu: File | `Import` / `Import Project...` / `Import Metadata To` | Import media/project/metadata | Disabled | Dead |
| Menu: File | `Export` / `Export Metadata From` | Submenus | Disabled | Dead |
| Menu: File | `Export Project...` (`Ctrl+E`) | Export project JSON | Writes `project_export.json` in CWD | Working |
| Menu: File | `Quick Export...` | Open Deliver quick export | Switches to Deliver page | Working |
| Menu: File | `Project Manager...` (`Shift+0`) | Open Project Manager | Opens modal | Working |
| Menu: File | `Project Settings...` / `Project Notes...` / `Media Management...` / `Reconform from Bins...` | Settings & management dialogs | Disabled | Dead |
| Menu: Edit | `Undo` (`Ctrl+Z`) / `Redo` (`Ctrl+Shift+Z`) | Undo / Redo edit | Calls `Action::Undo` / `Action::Redo` | Working |
| Menu: Edit | `History` | History panel/submenu | Disabled | Dead |
| Menu: Edit | `Cut` / `Ripple Cut` | Copy + Lift / Ripple delete | Calls `copy_selected_clip()` + `DeleteClip` | Working |
| Menu: Edit | `Copy` / `Paste` | Copy / Paste clip at playhead | Calls `copy_selected_clip()` / `paste_clip_at_playhead()` | Working |
| Menu: Edit | `Paste Insert` / `Delete Gaps` / `Select All` | Advanced edit ops | Disabled | Dead |
| Menu: Edit | `Delete Selected` / `Ripple Delete` | Lift / Ripple delete | Calls `Action::DeleteClip` | Working |
| Menu: Edit | `Deselect All` | Clear clip selection | Calls `engine.select_clip(None)` | Working |
| Menu: Edit | `Insert` (`F9`) / `Overwrite` (`F10`) / `Append to End` (`Shift+F12`) | 3-point edit from pool | Uses first asset in `media_pool` on track 1 | Working |
| Menu: Edit | `Replace` / `Place on Top` / `Ripple Overwrite` / `Fit to Fill` | Edit placement ops | Disabled | Dead |
| Menu: Trim | `Normal Edit Mode` (`A`) / `Blade Edit Mode` (`B`) | Select tool | Calls `Action::SelectTool` | Working |
| Menu: Trim | `Trim Mode` / `Range Selection` / `Dynamic Trim` / `Slip/Slide` | Trim modes | Disabled | Dead |
| Menu: Trim | `Trim Left -1f/+1f` / `Trim Right -1f/+1f` | Frame-accurate trim | Calls `engine.trim_clip` | Working |
| Menu: Trim | `Trim Start` / `Trim End` / `Extend Edit` / `Fade In` / `Fade Out` / `Crossfade Selection` | Trim & fade ops | Disabled | Dead |
| Menu: Timeline | `Add Transition` (`Ctrl+T`) | Add Cross Dissolve at playhead | Calls `engine.add_transition(1, playhead, "Cross Dissolve", 12)` | Working |
| Menu: Timeline | `Add Video Only Transition` / `Add Audio Only Transition` | Channel-specific transition | Disabled | Dead |
| Menu: Timeline | `Razor` (`Ctrl+B`) / `Split Clips` | Split at playhead | Calls `Action::SplitAtPlayhead` | Working |
| Menu: Timeline | `Join Clips` / `Detect Scene Cuts` / `Multicam` / `Record Voiceover` / `Match Frame` | Timeline ops | Disabled | Dead |
| Menu: Timeline | `Snapping [ON/OFF]` (`N`) | Toggle snapping | Calls `engine.set_snapping` | Working |
| Menu: Timeline | `Linked Selection [ON/OFF]` (`Ctrl+Shift+L`) | Toggle linked selection | Calls `engine.set_linked_selection` | Working |
| Menu: Timeline | `Track Lock` / `Sync Lock` | Submenus | Disabled | Dead |
| Menu: Clip | `New Compose Clip...` | Open Compose (Fusion) page | Switches to `Page::Fusion` | Working |
| Menu: Clip | `New Compound Clip...` / `Enable/Disable Clip` / `Link Clips` / `Change Clip Duration...` / `Clip Speed` / `Auto Align` / `Audio Operations` / `Render Cache` / `Find Clip in Media Pool` | Clip ops | Disabled | Dead |
| Menu: Mark | `Mark In` (`I`) / `Mark Out` (`O`) / `Clear In and Out` (`Alt+X`) | Mark range | Calls `Action::MarkIn` / `MarkOut` / `ClearMarks` | Working |
| Menu: Mark | `Add Marker` (`M`) / `Delete Marker` (`Alt+M`) | Marker add / delete nearest | Calls `Action::AddMarker` / `engine.delete_marker` | Working |
| Menu: Mark | `Clear In` / `Clear Out` / `Mark Clip` / `Create Subclip` / `Modify Marker...` / `Add Flag` / `Set Clip Color` | Mark ops | Disabled | Dead |
| Menu: View | `Source/Timeline Viewer` (`Q`) | Toggle viewer focus | Calls `Action::ToggleViewerFocus` | Working |
| Menu: View | `Zoom to Fit` (`Shift+Z`) | Fit timeline to view | Calls `Action::ZoomToFit` | Working |
| Menu: View | `Bypass Color and Fusion` / `Safe Area` / `Rulers` / `Guides` | View overlays | Disabled | Dead |
| Menu: View | `Show File Names` / `Show Markers` / `Show Flags` | View toggles | Rendered enabled (`true`) but click ignored | Dead |
| Menu: Playback | `Play Reverse` (`J`) / `Stop` (`K`) / `Play Forward` (`L`) / `Pause/Start` (`Space`) | Transport & shuttle | Calls corresponding `Action` | Working |
| Menu: Playback | `Go to Start` (`Home`) / `Go to End` (`End`) | Jump boundary | Calls `Action::JumpBoundary` | Working |
| Menu: Playback | `Use Optimized Media` / `Proxy Handling` / `Timeline Playback Resolution` / `Render Cache` / `Loop/Unloop` | Playback settings | `Use Optimized Media` enabled no-op; others disabled | Dead |
| Menu: Compose | `Reset Composition` | Reset node graph | Resets `fusion_graph` to default | Working |
| Menu: Compose | `Show Toolbar` / `Compose Settings...` / `Macro Editor...` / `Import` / `Render All Savers` | Compose tools | `Show Toolbar` no-op; others disabled | Dead |
| Menu: Color | `Reset Selected Grade` / `Reset Node Graph` | Reset grade / graph | Calls `update_selected_grade(default)` / resets `color_graph` | Working |
| Menu: Color | `Nodes` / `Stills` / `Apply Grade` / `Append Node Graph` / `Auto Color` / `Printer Light Hotkeys` | Color ops | `Nodes` no-op; others disabled | Dead |
| Menu: Audio | All 10 items (`Bus Format`..`Show Clip Gain Line`) | Fairlight bus & automation ops | `Monitoring`/`Exclusive Solo`/`Show Clip Gain Line` no-op; others disabled | Dead |
| Menu: Workspace | `Switch to Page` submenu | Switch page | Switches to all 8 pages | Working |
| Menu: Workspace | `Toggle Media Pool` / `Toggle Inspector` / `Reset UI Layout` | Toggle workspace panels | Mutates `show_media_pool` / `show_inspector` (note: pages also keep their own local flags) | Partial |
| Menu: Workspace | `Video Scopes` / `Console` / `Scripts` | Workspace tools | `Video Scopes` no-op; others disabled | Dead |
| Menu: Help | `Keyboard Shortcuts` (`?`) | Open shortcuts window | Sets `*mc.show_shortcuts = true` | Working |

---

## 4. Media Page (`media_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Media | Toolbar `Media Storage` / `Clone Tool` / `Capture` | Switch Media tool views | Static labels | Dead |
| Media | Toolbar `Audio` / `Metadata` | Toggle side panels | Toggles `state.show_audio` / `state.show_metadata` | Working |
| Media | Folder path input + `Import Folder` | Import media on background thread | Calls `engine.start_import_folder` (accepts single file or folder, non-recursive) | Working |
| Media | Folder list items | Browse local folders | Lists `Videos` + up to 8 subfolders; clicking updates `selected_folder` | Partial |
| Media | Files in selected folder list | Preview/select files to import | Displays up to 12 filenames (read-only labels, not clickable/draggable) | Partial |
| Media | Splitters (Storage, Audio, Horizontal, Bins, Metadata) | Resize panes | All 5 splitters drag smoothly | Working |
| Media | Viewer zoom label (`29%`) | Select zoom level | Static text | Dead |
| Media | Preview viewer | Show selected Media Pool clip | Decodes & paints selected clip at native aspect ratio via `engine.clip_thumbnail` | Working |
| Media | Viewer transport (`\|<`, `<`, `>`, `>>`, `>\|`) | Control source playback | Dispatches timeline actions (moves timeline playhead, not independent source playhead) | Partial |
| Media | Embedded Audio `Meters` / `Waveform` tabs | Show real meters & waveform | Draws live `snap.meter_levels` (ch 1–2) and real `snap.waveform_samples` | Working |
| Media | `Bins` / `Smart Bins` (`Master`, `Keywords`, `Collections`) | Filter media pool | Static labels | Dead |
| Media | Media Pool table row click | Select clip for viewer & metadata | Sets `state.selected_asset_id` | Working |
| Media | Media Pool `[OFFLINE]` + `Relink` button | Detect & relink missing files | Checks `path.is_file()`; searches `selected_folder` via `engine.relink_offline_media` | Working |
| Media | Media Pool `Add` button | Append clip to timeline | Appends to unlocked Video/Audio track | Working |
| Media | `Metadata` panel | Inspect clip metadata | Shows Name, Resolution, Codec, FPS, Duration (no color space/audio channels/edit fields yet) | Partial |

---

## 5. Cut Page (`cut_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Cut | Toolbar tabs (`Media Pool`, `Sync Bin`, `Transitions`, `Titles`, `Effects`, `Keyframes`) | Switch left browser content | Switches `state.active_left_tab`; only `Media Pool` has real data | Partial |
| Cut | Toolbar `Inspector` / `Mixer` | Toggle Inspector / Mixer panels | Toggles flags, but neither panel is rendered in `draw_cut_page` | Dead |
| Cut | Toolbar `Full Screen` / `Quick Export` | Full screen viewer / export dialog | `Full Screen` ignored; `Quick Export` empty click handler | Dead |
| Cut | Left tab `Search` input | Filter media pool | Filters `media_pool` by name | Working |
| Cut | Left tab `Import` button | Open file picker / import | Empty click handler (`// Ready for native file dialog adapter`) | Dead |
| Cut | Media Pool row `Add` button | Append clip to timeline | Calls `engine.append_media_asset(asset.id, tid, None)` (hardcodes track 3 for `.wav`!) | Partial |
| Cut | Non-pool left tab items (`Sync Bin`..`Keyframes`) | Apply transitions/titles/effects | Static text labels | Dead |
| Cut | Viewer mode (`Source Clip` / `Source Tape` / `Timeline`) | Switch viewer source | Changes label badge only; always renders timeline frame | Partial |
| Cut | Viewer + `HQ` + timecode | Display real output frame | Calls `engine.preview_frame` at native aspect ratio | Working |
| Cut | Right vertical dB monitor meter | Live audio peak meter | Shows live `snap.meter_levels` when playing | Working |
| Cut | Middle toolbar (`Smart Insert`, `Append`, `Place on Top`) | Insert/append first pool clip | Calls `engine.append_media_asset` | Working |
| Cut | Middle toolbar (`Split`, `Marker`, transport, `Loop`) | Edit & transport | All wired except `Loop` only flips local `state.loop_playback` (not engine) | Partial |
| Cut | Upper Overview Timeline | Click/drag to scrub | Scrubs full timeline duration & paints clips | Working |
| Cut | Lower Detail Timeline (`Sel`/`Cut`, clips) | Select/cut/trim zoomed timeline | `Sel`/`Cut` work; clips are painted read-only (no click/drag-to-move/trim on Cut) | Partial |
| Cut | Bottom `Parameters` strip | Show playhead / In / Out | Displays live values | Working |
| Cut | Splitters (Pool\|Viewer, Upper\|Timeline) | Resize panes | Drag smoothly | Working |

---

## 6. Edit Page (`edit_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Edit | Toolbar tabs (`Media Pool`, `Effects`, `Index`, `Sound Library`, `Keyframes`) | Switch left panel | Switches `state.left_tab`; only `Media Pool` is real | Partial |
| Edit | Toolbar `Inspector` | Toggle right Inspector | Works (`state.show_inspector`) | Working |
| Edit | Toolbar `Metadata` / `Mixer` | Toggle Metadata / Mixer panels | Toggles flags, but panels are NOT rendered in `draw_edit_page` | Dead |
| Edit | Toolbar `Quick Export` | Open quick export | Static label | Dead |
| Edit | `Bins` / `Smart Bins` | Filter media pool | Static labels | Dead |
| Edit | Media Pool `Add` button | Append clip to timeline | Appends asset to track 1 or 2 | Working |
| Edit | Non-pool left tab items (`Effects`..`Keyframes`) | Add effects / jump index / browse SFX | Static labels | Dead |
| Edit | Center Viewer + `FIT` + transport | Display real output frame | Live `engine.preview_frame` at native aspect ratio; transport works (`FIT` label static) | Working |
| Edit | Inspector tabs (`Video`, `Audio`, `FX`, `Trans`, `Image`, `File`) | Show tab-specific controls | All 6 tabs render the exact same trim + grade + transform sliders | Partial |
| Edit | Inspector `L -1f`/`L +1f`/`R -1f`/`R +1f` | Frame-accurate edge trim | Calls `engine.trim_clip` | Working |
| Edit | Inspector grade sliders (`Contrast`, `Sat`, `Gain`) | Grade selected clip | Calls `engine.update_selected_grade` | Working |
| Edit | Inspector transform sliders (`Pos X/Y`, `Scale X/Y`, `Rotate`, `Opacity`, `Speed`, `Vol dB`) | Transform selected clip | Persisted via `update_selected_transform`, **not yet applied** in `export::render_timeline_frame` | Partial |
| Edit | Edit Toolbar (`Select`, `Blade`, `Split`, `Lift`, `Ripple`, `Snap`, `Link`, `Marker`, `In`, `Out`, `Clear`, `+V`, `+A`, `Zoom`) | Full edit strip | All wired directly to `EditorEngine` | Working |
| Edit | Timeline Ruler | Click/drag to scrub playhead | Scrubs smoothly with timecode ticks | Working |
| Edit | Track Header `L` / `M` buttons | Lock / mute track | Calls `engine.toggle_track_lock` / `toggle_track_mute` | Working |
| Edit | Track Header badge / clip count | Show track info | Shows `V1`/`A1` (uses track index `ti+1`, so A1 shows `A2`!) | Partial |
| Edit | Timeline clip filmstrips / waveforms | Show real media thumbnails & PCM | Tiled native-aspect filmstrips + real PCM waveform bars | Working |
| Edit | Timeline clip click / drag-to-move | Select & move with snapping | Calls `engine.select_clip` & `engine.move_clip` with snapping | Working |
| Edit | Timeline transition wedges | Render transitions | Draws amber wedges at `tr.frame`; not clickable/resizable/composited | Partial |
| Edit | Left `Parameters` sidebar | Show timeline stats | Shows live FPS, track count, marker count | Working |
| Edit | Splitters (Bins, Pool, Viewer, Inspector, Params, Horizontal) | Resize panes | All drag smoothly | Working |

---

## 7. Fusion / Compose Page (`fusion_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Fusion | Toolbar `Effects` | Toggle Effects library | Toggles `state.show_effects` | Working |
| Fusion | Toolbar `Media Pool` / `Clips` / `Nodes` / `Metadata` / `Keyframes` / `Spline` | Toggle panels | Static/no-op labels | Dead |
| Fusion | Toolbar `Inspector` | Toggle right Inspector | Toggles `state.show_inspector` | Working |
| Fusion | Effects tab `Tools` (`Transform`, `ColorCorrector`, `Blur`, `Merge`) | Add node to graph | Calls `graph.add_node(kind)` | Working |
| Fusion | Effects tabs `Templates` / `LUTs` | Insert templates / LUTs | Static labels | Dead |
| Fusion | Dual Viewers (`Viewer 1` / `Viewer 2`) | Show output & input frames | Real `ExecGraph::evaluate` on Viewer 1, raw timeline frame on Viewer 2 | Working |
| Fusion | Transport (`\|<`, `>`/`\|\|`, `>\|`) | Step/play composition | Wired to engine transport | Working |
| Fusion | Node bar (`+ Merge`, `+ Blur`, `Bypass`, `Delete`) | Edit node graph | Mutates `graph` immediately | Working |
| Fusion | Node Canvas (`nodes.rs`) | Drag/select nodes & draw links | Draggable nodes, selectable, Bezier links (no wire drag-to-connect yet) | Partial |
| Fusion | Inspector `Tools` tab | Edit node parameters | Edits name & bypass toggle only (no numeric parameter sliders or keyframes yet) | Partial |
| Fusion | Inspector `Modifiers` tab | Edit animation modifiers | Same view as `Tools` (no modifiers implemented) | Dead |
| Fusion | Timeline / Export integration | Compose graph changes timeline output | **Isolated**: `fusion_graph` is UI-only state, not stored per clip or called by `render_timeline_frame` | Partial |
| Fusion | Splitters (Effects, Inspector, Viewer) | Resize panes | Drag smoothly | Working |

---

## 8. Color Page (`color_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Color | Toolbar `Effects` | Toggle Effects library | Toggles `state.show_effects` | Working |
| Color | Toolbar `Gallery` / `LUTs` / `Media Pool` / `Clips` / `Lightbox` / `Nodes` / `Timeline` | Switch Color panels | Static labels | Dead |
| Color | Viewer | Show graded frame at native aspect | Live `engine.preview_frame(pw, ph)` | Working |
| Color | Node bar (`+ Serial`, `Bypass`) + DAG status | Edit color node graph | Mutates `color_graph`, validates DAG topological order | Working |
| Color | Node graph integration | Nodes change actual picture | **Isolated**: `color_graph` is not evaluated inside `render_timeline_frame` | Partial |
| Color | Effects library list (10 blurs/vignette/grain) | Apply OFX/color effect | Static labels | Dead |
| Color | Primaries `Color Bars` / `Wheels` / `Reset` | Grade Lift/Gamma/Gain/Contrast/Sat/Offset | All wired to `engine.update_selected_grade` (updates timeline preview AND export!) | Working |
| Color | Color wheel 2D hue/chroma | Drag X+Y for tint+luma | Drag adjusts scalar `value` along X axis only | Partial |
| Color | `LUT` path + `Load` / `Clear` | Load `.cube`/`.3dl` LUT | Loads into `ColorPipeline`, persists in `project.lut_path`, applied in viewer & export | Working |
| Color | `Working Space` combo | Switch Linear Rec.709 / ACEScg | Updates `ColorPipeline` | Working |
| Color | `RGB Parade` scope tab | Real pixel-based scopes | Computed via `ScopeData::from_image` from real decoded preview pixels | Working |
| Color | `Keyframes` scope tab | Color keyframes editor | Shows timecode text only | Dead |
| Color | Splitters (Viewer, Nodes, Effects, Horizontal, Bottom) | Resize panes | Drag smoothly | Working |

---

## 9. Fairlight / Audio Page (`fairlight_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Fairlight | Toolbar `Mixer` | Toggle Mixer strip | Toggles `state.show_mixer` | Working |
| Fairlight | Toolbar `Media Pool` / `Effects` / `Index` / `Groups` / `Sound Library` / `ADR` / `Inspector` / `Metadata` / `Meters` | Toggle audio panels | Static labels | Dead |
| Fairlight | 24-ch Meter Bank + Peak dBFS readout | Live peak meters | Shows live `snap.meter_levels` (ch 1–2) scaled by `master_db` | Working |
| Fairlight | Transport (`<<`, `>`/`\|\|`, `[]`, `>>`) | Shuttle & play/pause | Wired to engine transport | Working |
| Fairlight | Audio timeline lanes + green clips | Real PCM waveforms + playhead | Draws real decoded PCM waveforms on audio clips (read-only, no drag/fade/gain line) | Partial |
| Fairlight | Mixer `Bus 1` fader (`master_db`) | Control output volume | Scales UI meters only; does NOT affect `waveOut` playback or export | Partial |
| Fairlight | Mixer track `M` button | Mute audio track | Calls `engine.toggle_track_mute` | Working |
| Fairlight | Splitters (Meter, Mixer) | Resize panes | Drag smoothly | Working |

---

## 10. Deliver / Export Page (`deliver_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Deliver | Toolbar `Render Settings` / `Tape` / `Clips` / `Render Queue` | Switch Deliver views | Static labels | Dead |
| Deliver | `File Name` / `Location` inputs | Configure export path | Used when queueing export job | Working |
| Deliver | Settings tab `Video` (`Format`, `Codec`, `Bit Depth`, `Resolution`) | Configure encoder | Wired to `ExportPreset` | Working |
| Deliver | Settings tabs `Audio` / `File` | Configure audio codec / filename pattern | Static read-only labels | Dead |
| Deliver | `Add to Render Queue` button | Queue real background export | Queues `ExportJob` with `ExportSourceMode::Media`, atomic temp file, `WmfEncoder`/`FfmpegEncoder`/PNG fallback | Working |
| Deliver | Viewer + Timeline Range | Preview export range | Live `engine.preview_frame` + playhead indicator (cannot drag In/Out range here) | Partial |
| Deliver | Render Queue `Cancel Active` / per-job `Cancel` | Cancel running/queued exports | Calls `engine.render_queue().cancel(job.id)` | Working |
| Deliver | Progress bar, frame count, output path, error readout | Live job feedback | Polls worker pool every 100 ms | Working |
| Deliver | Video export audio muxing | Export audio + video together | `WmfEncoder` called with `None` for audio source; audio not yet muxed into video export | Partial |
| Deliver | Splitters (Left, Right, Viewer) | Resize panes | Drag smoothly | Working |

---

## 11. Plugins & Ecosystem Page (`plugins_page.rs`)
| Page | Control | Expected Behaviour | Current Behaviour | Status |
|---|---|---|---|---|
| Plugins | Toolbar tabs (5 tabs) | Switch sub-pages | All 5 tabs switch and render real content | Working |
| Plugins | `Add Path & Rescan` / `Rescan` | Discover OpenFX/VST3/LV2 manifests | Scans dirs via `engine.add_plugin_search_dir` / `refresh_plugins` | Working |
| Plugins | Per-plugin `Enable`/`Disable`, `Clear Error`, `Echo`, `Pixel`, `Invert Preview`, `Crash Test`, `Fail Test` | Process-isolated worker invocation | Wired to `engine.invoke_plugin` with crash containment | Working |
| Plugins | Asset Library `Add Asset`, `Add Export Preset`, `Save Manifest`, `Add Version`, `Checkout`, `Thumbnail from Preview`, `Search` | Manage versioned assets & manifest | All wired to `engine.asset_library()` | Working |
| Plugins | Captions `Load Sample`, `Parse`, `Export` (SRT/WebVTT/ASS) | Parse/convert captions | Wired to `nle_core::captions` | Working |
| Plugins | Titles `Load Sample`, `Render`, `Render File` (SVG/Lottie) | Render titles to RGBA preview | Wired to `nle_core::titles` | Working |
| Plugins | Font `Inspect License` | Read TTF/OTF license metadata | Wired to `load_font_metadata` | Working |
| Plugins | Interchange `Write EDL`, `Export FCPXML`, `Export OTIO`, `Parse EDL`, `Import OTIO Summary` | Open timeline interchange | Wired to `nle_core::interchange` | Working |
| Plugins | Interchange `Export AAF` | Report unsupported honestly | Returns explicit error explaining structured-storage writer is needed | Partial |
| Plugins | Licensing tab | Display plugin & crate licenses | Lists warnings, licenses, and session summary | Working |

---

## 12. Keyboard Shortcuts (`crates/nle-core/src/shortcuts.rs` & `main.rs`)
All 23 bindings in `shortcut_catalog()` are wired in `map_egui_key` + `resolve_shortcut`:
`Shift+2..9`, `Shift+0` (Project Manager), `Shift+?` (Shortcut modal), `Space`, `J`/`K`/`L`, `Left`/`Right`, `Up`/`Down`, `Home`/`End`, `A`, `B`, `Ctrl+B`, `I`/`O`, `Alt+X`, `M`, `Delete`/`Backspace`, `Ctrl+Z`, `Ctrl+Shift+Z`/`Ctrl+Y`, `Shift+Z`, `Q`.

Menu labels that advertise shortcuts **not** yet mapped in `map_egui_key` / `resolve_shortcut`:
- `Ctrl+S`, `Ctrl+Shift+S`, `Ctrl+E`, `Ctrl+C`, `Ctrl+V`, `Ctrl+X`, `Ctrl+Shift+X`, `Ctrl+T`, `Alt+M`, `N`, `Ctrl+Shift+L`, `F9`, `F10`, `Shift+F12` — **Dead** as keyboard shortcuts (though their menu buttons work).
