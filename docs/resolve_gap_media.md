# PrismLab Media Page Gap Audit vs. Reference Screenshot

> **Reference screenshot inspected**: `media_1798212548685_ed7b9ed3.png` (Media page, empty project state).
> **PrismLab code inspected**: `crates/nle-desktop/src/media_page.rs`, `crates/nle-desktop/src/main.rs`, `crates/nle-desktop/src/menus.rs`.
> **No application code was modified in this task** (per Section 12).

## Status Key
- **Working**: Control exists in PrismLab and performs the real job shown in the reference screenshot.
- **Partial**: Control exists, but is missing part of the reference behaviour (e.g., read-only, static subset, or missing sub-controls).
- **Dead**: Control is visible in PrismLab as a label or button that does nothing when clicked.
- **Missing**: Control is visible in the reference screenshot and has no matching control in PrismLab yet.

---

## Summary Counts
| Status | Count |
|---|---:|
| Working | 18 |
| Partial | 10 |
| Dead | 5 |
| Missing | 25 |

---

## 1. Top Menu Bar & Media Page Toolbar
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Menu bar | 13 menus (`File`..`Help`) | `menus.rs` 13 menus | Core items wired; many submenus disabled (see `docs/button_audit.md`) | Partial |
| Page toolbar (left) | Sidebar collapse/expand chevron (`v`) | None | No toolbar collapse button | Missing |
| Page toolbar (left) | `Media Storage` button | `media_page.rs:68` `Media Storage` label | Static label (no toggle/view switch) | Dead |
| Page toolbar (left) | `Clone Tool` button | `media_page.rs:71` `Clone Tool` label | Static label (checksum backup not implemented) | Dead |
| Page toolbar (center) | Project title (`New Project 1`) + `Edited` marker | `media_page.rs:88` `"{name}  \|  Edited"` (placed right) | Always shows `Edited` even when `!engine.is_dirty()` | Partial |
| Page toolbar (right) | `Audio` toggle | `media_page.rs:82` `Audio` selectable label | Toggles `state.show_audio` (shows/hides Embedded Audio panel) | Working |
| Page toolbar (right) | `Metadata` toggle | `media_page.rs:78` `Metadata` selectable label | Toggles `state.show_metadata` (shows/hides Metadata panel) | Working |
| Page toolbar (right) | `Inspector` toggle | None on Media page | No Inspector toggle or panel on Media page | Missing |
| Page toolbar (right) | `Capture` toggle | `media_page.rs:75` `Capture` label | Static label (deck/live capture not implemented) | Dead |

---

## 2. Upper-Left: Media Storage (Drives & Folders Tree)
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Media Storage header | Folder/volume tree showing real drives (`Acer (C:\) (Usage: 92%)`) & `Videos` | `media_page.rs:150` `state.folders` | Shows `Videos` + up to 8 direct subfolders; no real OS drive enumeration or disk usage % | Partial |
| Media Storage header | Expand/collapse tree chevrons (`>`) per folder | None | Flat list only; cannot expand nested subfolders | Missing |
| Media Storage header | Back/Forward navigation arrows (`< >`) | None | No directory navigation history | Missing |
| Media Storage | Path text box + `Import Folder` button | `media_page.rs:135-143` | Accepts file or folder path (quotes trimmed); runs streaming recursive background import (`start_import_folder`) | Working |
| Media Storage | Status message | `media_page.rs:145-147` | Shows streaming `"Importing X/Y..."` and per-file errors | Working |
| Media Storage | Resizable splitter (`Storage \| Viewer`) | `media_page.rs:176-183` | Drags smoothly | Working |

---

## 3. Upper-Middle: Media Storage File Browser
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| File browser bar | Thumbnail size slider | None | No thumbnail size slider in Media Storage | Missing |
| File browser bar | Sort dropdown | None | Files are unsorted `fs::read_dir` order | Missing |
| File browser bar | Grid / List view toggle icons | None | Plain text list only | Missing |
| File browser bar | Search button / input | None | No search filter for folder files | Missing |
| File browser bar | Overflow menu (`...`) | None | No overflow options menu | Missing |
| File browser body | Thumbnail grid of clips in selected folder | `media_page.rs:159-169` | Displays up to 12 read-only filenames (no thumbnails, not clickable or draggable to pool) | Partial |

---

## 4. Upper-Center: Preview Viewer & Transport
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Viewer top bar | Zoom percentage dropdown (`29% v`) | `media_page.rs:194` `"29%"` label | Static hardcoded `"29%"` text (no zoom dropdown) | Dead |
| Viewer top bar | Clip name / source dropdown | None (name drawn over video frame) | No dropdown to switch clip or source | Missing |
| Viewer top bar | Timecode readout (`00:00:00:00`) | `media_page.rs:196` `&snap.timecode` | Shows timeline timecode (not selected source clip timecode) | Partial |
| Viewer top bar | `HQ` proxy/quality badge dropdown | None | No quality/proxy toggle on Media viewer | Missing |
| Viewer top bar | Overflow menu (`...`) | None | No viewer options menu | Missing |
| Viewer canvas | Preview image at native aspect ratio | `media_page.rs:203-253` | Decodes & paints selected Media Pool clip via `engine.clip_thumbnail` at native aspect | Working |
| Viewer canvas | Source scrub bar with In/Out handle | None | No scrub bar or In/Out handles below viewer | Missing |
| Viewer transport | Viewer mode dropdown (filmstrip/source) | None | No mode dropdown | Missing |
| Viewer transport | Volume / mute button | None | No volume slider/mute button on Media viewer | Missing |
| Viewer transport | Previous frame / Jump start (`\|<`, `<`) | `media_page.rs:255-260` | Moves timeline playhead (not independent source playhead) | Partial |
| Viewer transport | Stop button | None | Only play/pause toggle (`>` / `\|\|`) | Missing |
| Viewer transport | Play / Pause (`>`) | `media_page.rs:261-263` | Calls `Action::TogglePlayPause` | Working |
| Viewer transport | Fast forward (`>>`) | `media_page.rs:264-266` | Calls `Action::ShuttleForward` | Working |
| Viewer transport | Loop button | None | No loop toggle button on Media viewer | Missing |
| Viewer transport | Jump end (`>\|`) | `media_page.rs:267-269` | Calls `Action::JumpBoundary { to_end: true }` | Working |
| Viewer transport | Mark In / Mark Out buttons | None | Keyboard-only (`I`/`O`), no buttons in viewer bar | Missing |

---

## 5. Upper-Right: Embedded Audio
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Embedded Audio | `Meters` tab | `media_page.rs:307-316` | Switches to 16-ch + Monitor meter view | Working |
| Embedded Audio | `Waveform` tab | `media_page.rs:297-306` | Switches to real decoded PCM waveform view | Working |
| Embedded Audio | 16 channel bars (`1..16`) + `Monitor` column + dB scale (`0` to `-50`) | `media_page.rs:326-358` | Layout matches screenshot; only channels 1–2 show live `snap.meter_levels` (ch 3–16 and Monitor stay empty) | Partial |
| Embedded Audio | Overflow menu (`...`) | None | No audio panel options menu | Missing |
| Embedded Audio | Resizable splitter (`Viewer \| Audio`) | `media_page.rs:276-283` | Drags smoothly | Working |

---

## 6. Bottom-Left: Bins & Smart Bins
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Media Pool toolbar | Sidebar toggle, `< >` bin history, Link/Relink, Import, Sync, Cloud icons | None | No toolbar above Bins/Master on Media page | Missing |
| Bins header | `+` button to add new bin | None | No add-bin button | Missing |
| Bins list | `Master` bin + user bins (add/rename/delete) | `media_page.rs:407` `let _ = ui.selectable_label(true, "Master")` | Static `Master` label only; cannot create, rename, delete, or select bins | Dead |
| Smart Bins header | `+` button to add smart bin | None | No add-smart-bin button | Missing |
| Smart Bins list | `Keywords` & `Collections` expandable groups | `media_page.rs:411-412` | Static muted labels (no filtering or expansion) | Partial |
| Bins splitter | Resizable splitter (`Bins \| Master`) | `media_page.rs:418-425` | Drags smoothly | Working |

---

## 7. Bottom-Center: Master Media Pool
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Pool toolbar | View dropdown (Grid/List/Metadata), Thumbnail size, Search, Sort, `...` | None | Always renders a single table (`egui::Grid`) | Missing |
| Pool content | Thumbnail cards with clip-type badge & **red "used" underline** | `media_page.rs:440-498` | Table rows showing Name, Resolution, Codec, Frames, `Add` button (no thumbnails, no clip-type badge, no red used indicator) | Partial |
| Pool row click | Select clip for viewer & metadata | `media_page.rs:455-463` | Sets `state.selected_asset_id` | Working |
| Pool offline state | Offline badge + `Relink` | `media_page.rs:449-477` | Shows `[OFFLINE]` badge + working `Relink` button | Working |
| Pool `Add` button | Append clip to timeline | `media_page.rs:478-494` | Appends to first unlocked Video/Audio track | Working |
| Horizontal splitter | Resizable splitter (`Upper \| Lower`) | `media_page.rs:375-382` | Drags smoothly | Working |

---

## 8. Bottom-Right: Metadata Panel
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Metadata empty state | `"Nothing to inspect"` | `media_page.rs:543` | Shows `"Nothing to inspect"` when no clip is selected | Working |
| Metadata populated | Full metadata fields with **editable** entries (Shot, Scene, Take, Keywords, Comments, Color Space, Audio Ch, etc.) | `media_page.rs:525-541` | Read-only 4-row grid (Resolution, Codec, Frame Rate, Duration) — no editable fields, no color/audio info | Partial |
| Metadata splitter | Resizable splitter (`Master \| Metadata`) | `media_page.rs:505-512` | Drags smoothly | Working |

---

## 9. Bottom Page Bar
| Zone | Reference Screenshot Control | Matching PrismLab Control | Current Behaviour | Status |
|---|---|---|---|---|
| Bottom bar (left) | App branding | `main.rs:230` `PrismLab` | Shows PrismLab branding (no proprietary Resolve name/icon) | Working |
| Bottom bar (center) | Page tabs (`Media`, `Cut`, `Edit`, `Fusion`, `Color`, `Fairlight`, `Deliver`) + active highlight | `main.rs:238-288` | All 8 tabs (including `Plugins`) work with active accent top line | Working |
| Bottom bar (right) | `Home` (Project Manager) icon button | None in bottom bar (accessible via `Shift+0` / `File → Project Manager...`) | Missing in bottom bar | Missing |
| Bottom bar (right) | `Settings` (gear / Project Settings) icon button | None in bottom bar | Missing in bottom bar | Missing |

---

## Prioritized Media Page Gaps (for Approval)
1. **Drives & Folders Browser**: enumerate real OS drives (with free/used %), expandable folder tree, and clickable/thumbnail middle file browser (no 12-file display cap).
2. **Real Media Pool Thumbnails & Used Indicator**: render background thumbnails (`engine.request_thumbnail`) in the pool with a clip-type badge and red underline when used on the timeline.
3. **Bins & Smart Bins**: add/rename/delete bins + filterable Keywords & Collections smart bins.
4. **Viewer Bar & Independent Source Playhead**: live zoom selector, clip dropdown, scrub bar, Stop/Loop/Volume controls, and source In/Out marks independent of the timeline playhead.
5. **Editable Metadata Panel**: add Color Info, Audio channels/sample rate, file path, plus editable Description/Keywords/Comments saved in the project.
6. **Toolbar & Bottom Bar Polish**: show `Edited` only when `engine.is_dirty()`, add `Home` (Project Manager) & `Settings` buttons at the bottom-right, and disable unimplemented items (`Clone Tool`, `Capture`, `Inspector`) with honest hover tooltips.
