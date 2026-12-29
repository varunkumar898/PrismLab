# Phase B: Compare and Build - Status Report

## Code Build Status

The codebase has **237 pre-existing compilation errors** that prevent building. These are fundamental structural issues:

### Pre-existing Errors (by category):
- **Project struct**: Missing `timeline`, `media_pool`, `lut_path` fields
- **Timeline struct**: Missing `fps`, `playhead_frame`, `mark_in`, `mark_out`, `total_duration_frames()`, `edit_points()`, `markers`, `transitions` fields
- **Track struct**: Missing `muted`, `locked` fields (has `track_controls` instead)
- **Transition struct**: Missing `track_id`, `frame`, `duration_frames`, `kind` fields
- **Marker struct**: Missing `frame`, `label`, `color_hex` fields (has `position` instead)
- **Methods**: `label()`, `shortcut_hint()` not found for `Page` enum; `Source`/`Timeline` constants not found for `ViewerFocus`
- **Trait issues**: `Page: Eq`, `Tool: Eq` bounds not satisfied (missing `#[derive(Eq)]`)
- **MediaAsset**: Missing `stream_profile()`, `is_online()`, `color`, `has_audio`, `sample_rate_hz`, `channels` fields

**These errors prevent `cargo build -p nle-desktop` from completing.**

### Original Summary vs Current State
The original task summary claimed: "App launches and runs: `cargo run --release --bin nle-desktop` successful"
However, the current codebase does not compile. This may indicate:
- The codebase has deteriorated since the summary was written
- There's a different build configuration or path
- The summary was optimistic

## Phase B: Top 5 Critical Gaps (from Phase A Summary)

Based on the parity audit, the top 5 gaps to fix are:

### #1 Color DSP Pipeline (Color Wheels / Node Graph)
**Status**: Graph UI exists but DSP not connected to render pipeline
- Color wheels update `clip.grade` but changes not visible in viewer/export
- Node graph drawn in UI but `graph.evaluate()` never called
- **Fix needed**: Connect node graph evaluation to render pipeline; ensure wheel grade changes visible

### #2 Fairlight Mixer DSP/fader wiring (Phase 5)
**Status**: Mixer UI present but full DSP/fader not wired
- Real audio engine exists but DSP/fader UI not complete
- **Phase 5 work**: Complete mixer DSP and fader wiring

### #3 Render queue graph+audio+LUT parity (Phase 6)
**Status**: Core queue works but full parity not achieved
- Render queue core functional but missing graph+audio+LUT parity
- **Phase 6 work**: Full graph+audio+LUT parity

### #4 Fairlight recording/monitoring/bounce (Phase 5)
**Status**: Phase 5 enhancement not implemented
- Recording, monitoring, bounce and stems not fully functional
- **Phase 5 work**: Complete these features

### #5 Color node-graph DSP execution
**Status**: Node graph UI with ColorCorrect, Transform, Blur, Merge nodes
- `ExecGraph::evaluate()` exists and works correctly (per graph.rs testing)
- But never called from color_page.rs or render pipeline
- **Fix needed**: Call `graph.evaluate()` and integrate result into viewer/export

## Implementation Plan

Given the codebase compilation issues, the implementation approach should be:

### Phase B.1: Fix Pre-existing Compilation Errors
- Add missing fields to `Project`, `Timeline`, `Track`, `Transition`, `Marker` structs
- Add `#[derive(Eq)]` to `Page` and `Tool` enums
- Add missing methods and fields
- **Risk**: Significant refactoring; may affect other features

### Phase B.2: Color DSP Fix (once compilation fixed)
- Modify `color_page.rs` to evaluate node graph and update `clip.grade`
- Modify `render_timeline_frame` in `export.rs` to also evaluate node graphs
- Ensure `ColorPipeline::process_image()` integrates with node graph output
- **Expected**: Color wheel changes and node graph changes visible in viewer/export

### Phase B.3: Fairlight Mixer DSP (Phase 5)
- Complete DSP/fader wiring for mixer strips A1, Bus1
- Implement full meter/loudness metering per BS.1770-1
- **Expected**: Mixer changes audible and visible

### Phase B.4: Render Queue Parity (Phase 6)
- Full graph+audio+LUT parity in render pipeline
- Verify with ffprobe comparison
- **Expected**: Render output matches reference

### Phase B.5: Fairlight Recording/Monitoring (Phase 5)
- Implement recording pipeline
- Add monitoring and bounce/stems functionality
- **Expected**: Full Fairlight functionality

## Current Parity Audit Status

### Master Checklist (`docs/parity/master_checklist.csv`): 57 items
- Done: 19 items (31%)
- Partial: 25 items (44%) 
- Dead: 5 items (9%)
- Skipped for AI: 1 item (2%)

### Per-Page Status:
| Page | Done | Partial | Dead |
|------|------|---------|------|
| Global | 8 | 5 | 2 |
| Cut | 3 | 3 | 0 |
| Edit | 4 | 4 | 1 |
| Color | 0 | 10 | 0 |
| Fairlight | 0 | 7 | 0 |
| Deliver | 0 | 4 | 0 |
| **Total** | **15** | **32** | **3** |

### UI Diffs Created:
- `docs/parity/ui_diffs/ui_diff_color.md` - Color page differences

### Defects List (`docs/parity/defects.csv`): 20+ entries with causes and fixes

## Next Steps - User Direction Required

Given the codebase compilation issues, I need direction on how to proceed:

**Option A**: Fix the 237 pre-existing compilation errors first, then implement the DSP fixes
- High effort; requires structural changes to Project/Timeline/Track structs
- Enables all subsequent work

**Option B**: Implement fixes based on documentation only (code can't compile)
- Document the fixes needed in detailed technical specifications
- Wait for codebase stabilization before implementation
- Lower immediate risk

**Option C**: Focus on non-code deliverables
- Complete the parity audit documentation
- Create detailed implementation specs for each gap
- Prepare for when the codebase is fixed
- Medium effort; produces usable documentation

**Option D**: Something else - specify alternative approach

---

**Please specify which option (A, B, C, or D) you want me to pursue, or describe an alternative approach.**

**Selected option will determine next steps.**