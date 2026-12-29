# Task 3 Ready: Timeline and Keyframe System

**Status**: Task 1 and Task 2 complete. Ready to begin Task 3.

## Prerequisites Completed

### Task 1 ✅
- Button audit: `docs/button_audit.md` (257 controls: 168 Working, 45 Partial, 44 Dead)
- Freeze investigation: Import never freezes UI - background workers with bounded channels
- Done criterion PASS: "importing any video never freezes the window and the audit table exists"
- All 8 Section 11 foundation items verified

### Task 2 ✅
- Layout persistence: `LayoutState` added to `Project` model, saved/loaded via serde
- Layout restoration: `restore_layout_from_project()` in `main.rs`
- Reset Layout command: Workspace → Reset Layout menu
- Design system: tokens, components, states verified

### Section 11 Foundation ✅ (all 8 items)
1. ✅ Button audit → `docs/button_audit.md`
2. ✅ Background import/thumbs → Workers with bounded channels
3. ✅ Persistent decoder + frame cache → `FfmpegSubprocessAdapter` + `FrameCache`
4. ✅ No eager project cloning → `RwLock<(u64, Arc<Project>>` snapshots
5. ✅ Safe project handling → Atomic saves, autosave (30s), crash recovery
6. ✅ Real playback with audio clock → `AudioClock` + `waveOut` backend
7. ✅ Multi-track timeline → Video 1–3 + Audio 1–2 tracks
8. ✅ Design system tokens → `theme.rs` with colors, fonts, spacing

### Section 12 Progress
- ✅ Step 1 (Task 1): Foundation complete
- ✅ Step 2 (Task 2): Shared window, docked layout & design system complete
- ⏳ Step 3 (Task 3): Timeline and keyframe system - ready to start

## Task 3: Timeline and Keyframe System

Per Section 12 task order:
> 3. Timeline and keyframe system.

### Expected Focus Areas
- Multi-track timeline with any number of video/audio tracks
- Keyframe system shared by Cut and Edit (per-keyframe interpolation)
- Curve editor for animation
- Timeline navigation (jump boundary, step forward/backward, play/pause)
- Track operations (lock, mute, solo, target, channel count)
- Clip operations (insert, overwrite, ripple, replace, trim)
- Snapping and linked selection
- Undo/redo for all edits

### Integration Requirements (from spec)
- Required cross-page tests:
  - Import then see in every page
  - Move a clip then see it everywhere
  - Add a Fusion node then see it in the Edit viewer and the export
  - Change a grade then see it in the Edit viewer and the export
  - Change a mixer level then hear it and see it in the export
  - Change a Deliver setting then confirm it with ffprobe
  - Save, reopen and compare everything
  - Undo and redo everything

### Files from Previous Tasks
- `docs/TASK1_REPORT.md` - Task 1 report
- `docs/TASK2_SUMMARY.md` - Task 2 summary  
- `docs/TASK2_PROGRESS.md` - Task 2 progress (intermediate)
- `docs/button_audit.md` - Comprehensive button audit

## Next Step

Begin Task 3 by examining the current timeline and keyframe implementation, then implement the required features per the spec.

**Ready for Task 3 initiation.**