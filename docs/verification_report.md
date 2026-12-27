# Verification Report — Clean Build & App Run

**Date:** 2026-12-27
**Branch:** `fix/core-clean-build` (base `main` @ `a5a558a`)
**Task:** Section 1 build fix → Section 2 clean verification + manual app run (Section 13 step 1)
**Verdict:** ✅ **Build gates PASS on the committed tree** (`cargo check`, `cargo clippy -D warnings`, `cargo test`, `cargo build` all exit 0). Manual app steps 1–6 and 8 run end-to-end; **step 7 (add keyframe) FAILS due to a missing UI control** and **export is video-only (silent)** — both are pre-existing losses/limitations recorded as gaps for later branches, not regressions from this fix. `cargo fmt --check` still fails on pre-existing repo-wide formatting.

---

## 1. Verification environment

| Item | Value |
|------|-------|
| Repository | `C:\Users\varun\Desktop\DR\resolve-rs` (remote `https://github.com/varunkumar898/PrismLab.git`) |
| Platform | Windows, `aarch64-pc-windows-gnullvm` toolchain |
| rustc | 1.99.1 (58cf8f9c3 2026-10-13) |
| cargo | 1.99.1 (5f94df478 2026-08-27) |
| ffmpeg | Not installed system-wide; for manual steps the app was launched with `PRISMLAB_FFMPEG_DIR` pointing at a downloaded ffmpeg 9.1 essentials build (needed for real import/export) |
| Fix commit | `c0a7a0b` — `fix(core): restore model and engine lost in Task 3 merge` (6 files, +1443 / −496 vs `main`) |

---

## 2. Pre-fix baseline (fresh clone of `main` @ `a5a558a`, clean tree)

A fresh clone of committed `main` (`a5a558a`, equal to `origin/main`) was verified before any fix. Earlier "0 errors" claims were based on uncommitted local edits and were **not** reproducible on committed `main`.

| # | Command | Exit | Result | Log |
|---|---------|------|--------|-----|
| 1 | `cargo clean` | 0 | Pass — `Removed 0 files` (fresh clone) | `verify_01_clean.txt` |
| 2 | `cargo check --workspace --all-targets` | **101** | **FAIL — 237 errors in `nle-core` (lib); 247 errors in `nle-core` (lib test); 3 warnings** | `verify_02_check.txt` (4013 lines) |
| 3 | `cargo clippy --workspace --all-targets -- -D warnings` | **101** | **FAIL — 240 errors `nle-core` (lib); 250 errors `nle-core` (lib test)** | `verify_03_clippy.txt` |
| 4 | `cargo test --workspace` | **101** | **FAIL — did not compile; 0 tests ran** | `verify_04_test.txt` |
| 5 | `cargo build -p nle-desktop --bin PrismLab` | **101** | **FAIL — `nle-core` lib 237 errors; no `PrismLab.exe` produced** | `verify_05_build_desktop.txt` |
| 6 | `cargo fmt --check` (supplementary) | **1** | **FAIL — formatting diffs (12129 lines)** | `verify_06_fmt.txt` |

Baseline logs live in the fresh clone at `C:\Users\varun\AppData\Local\Temp\opencode\prismlab-verify\`.

### Exact final lines of pre-fix `cargo check --workspace --all-targets`

```
Some errors have detailed explanations: E0204, E0277, E0432, E0560, E0574, E0599, E0609.
For more information about an error, try `rustc --explain E0204`.
warning: `nle-core` (lib) generated 3 warnings
error: could not compile `nle-core` (lib) due to 237 previous errors; 3 warnings emitted
warning: build failed, waiting for other jobs to finish...
Some errors have detailed explanations: E0063, E0204, E0277, E0432, E0560, E0574, E0599, E0609.
warning: `nle-core` (lib test) generated 3 warnings (3 duplicates)
error: could not compile `nle-core` (lib test) due to 247 previous errors; 3 warnings emitted
```

### Pre-fix error breakdown (`cargo check --workspace --all-targets`)

| Error code | Count | Meaning |
|-----------|-------|---------|
| E0609 | 340 | no field on type (e.g. `no field 'timeline' on type '&Project'`) |
| E0560 | 64 | struct has no field with this name |
| E0599 | 35 | no method / variant / associated item |
| E0574 | 7 | expected struct/variant, found enum (`MediaAsset`) |
| E0277 | 5 | trait bound not satisfied (e.g. `Page: Eq`, `Tool: Eq`, `ValidationError: Display`) |
| E0432 | 2 | unresolved imports (`next_available_id`, `validate_project`) |
| E0204 | 1 | trait `Copy` cannot be implemented for type containing destructor |
| E0063 | 1 | missing field in initializer |

Errors by file: `engine.rs` 380, `interchange.rs` 28, `export.rs` 22, `model.rs` 10, `shortcuts.rs` 7, `audio.rs` 6, `lib.rs` 2.

Representative verbatim errors:

```
error[E0432]: unresolved imports `crate::model::next_available_id`, `crate::model::validate_project`
  --> crates\nle-core\src\engine.rs:10:48

error[E0574]: expected struct, variant or union type, found enum `MediaAsset`
    --> crates\nle-core\src\engine.rs:2267:13

error[E0609]: no field `timeline` on type `&Project`
    --> crates\nle-core\src\audio.rs:287:33

error[E0599]: no variant, associated function, or constant named `Plugins` found for enum `model::Page`
    --> crates\nle-core\src\shortcuts.rs:213:33

error[E0277]: the trait bound `model::Page: std::cmp::Eq` is not satisfied
error[E0277]: the trait bound `model::Tool: std::cmp::Eq` is not satisfied
error[E0277]: `model::ValidationError` doesn't implement `std::fmt::Display`
```

### Root cause

Commit `ff3fa83` ("Implement Task 3…") replaced the complete `crates/nle-core/src/model.rs` (538 lines at `4d026fb`, merge of PR #3) with an incompatible 371-line stub (`Project` only `id`/`name`, `MediaAsset` as an enum, missing `Page::Plugins`, `next_available_id`, `validate_project`, `Display for ValidationError`), while its `engine.rs` / `export.rs` / `shortcuts.rs` were written against an older branch. Merge `a5a558a` onto `main` then took the Task 3 versions of `model.rs`, `engine.rs`, `export.rs`, `shortcuts.rs`, `cut_page.rs` and `edit_page.rs`, discarding PR #3's working code and leaving `main` internally inconsistent.

---

## 3. Fix applied (`fix/core-clean-build`)

Commit `c0a7a0b` — `fix(core): restore model and engine lost in Task 3 merge`:

- Restored `crates/nle-core/src/model.rs`, `engine.rs` and `export.rs` from `4d026fb` (the working PR #3 merge).
- Kept Task 3's keyframe data model on top of the restored code:
  - `Clip::keyframes: Vec<(String, i64, f32)>` and `Clip::eval_parameter(...)` in `model.rs`, plus 19 model unit tests.
  - `keyframes: Vec::new()` added to 7 `Clip` initializers in `engine.rs` and 2 literals in `tests/phase5_audio_export_tests.rs`.
  - Keyframe value offset applied in `export.rs::render_timeline_frame`.
- Updated `crates/nle-desktop/src/edit_page.rs::draw_edit_toolbar` to accept `engine: &mut EditorEngine` and passed `&mut self.engine` from `main.rs` (the Task 3 toolbar referenced `engine` without it being in scope).
- `docs/verification/` added with the manual-run evidence screenshots listed in section 5.

Diff vs `main`: 6 files changed, 1443 insertions, 496 deletions. Diff vs `4d026fb` on the restored files: +276 / −1.

**Known scope loss (left for later branches):** `cut_page.rs` and `edit_page.rs` remain the Task 3 versions, so PR #3 UI work (including any interactive keyframe-add control) is not present on this branch. See section 6.

---

## 4. Post-fix clean verification (on committed tree `c0a7a0b`)

Exact commands run sequentially after `cargo clean` in `C:\Users\varun\Desktop\DR\resolve-rs`; logs in `C:\Users\varun\AppData\Local\Temp\opencode\postfix_logs\`.

| # | Command | Exit | Result | Log |
|---|---------|------|--------|-----|
| 1 | `cargo clean` | 0 | Pass — `Removed 20705 files, 16.5GiB total` | `01_clean.txt` |
| 2 | `cargo check --workspace --all-targets` | **0** | **PASS — 0 errors, 0 warnings** (3m 55s) | `02_check.txt` |
| 3 | `cargo clippy --workspace --all-targets -- -D warnings` | **0** | **PASS — 0 errors, 0 warnings** (25.76s) | `03_clippy.txt` |
| 4 | `cargo test --workspace` | **0** | **PASS — 106 passed, 0 failed, 0 ignored across 16 binaries + doc-tests** | `04_test.txt` |
| 5 | `cargo build -p nle-desktop --bin PrismLab` | **0** | **PASS — `target\debug\PrismLab.exe` produced (252,915,712 bytes)** (2m 31s) | `05_build_desktop.txt` |
| 6 | `cargo fmt --check` (supplementary) | **1** | **FAIL — pre-existing repo-wide formatting diff (12872 lines)**; not changed on this branch | `06_fmt.txt` |

Final lines:

```
# cargo check --workspace --all-targets
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 3m 55s

# cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 25.76s

# cargo build -p nle-desktop --bin PrismLab
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 31s
```

### Test breakdown (`cargo test --workspace`, exit 0)

| Test target | Passed | Failed |
|-------------|--------|--------|
| `nle-app` unit tests | 5 | 0 |
| `nle-core` unit tests (`model.rs` keyframe tests etc.) | 19 | 0 |
| `prismlab-sample-plugin` unit tests | 0 | 0 |
| `mesh_layer_tests` | 2 | 0 |
| `nle_tests` | 8 | 0 |
| `phase3_edit_workflow_tests` | 2 | 0 |
| `phase3_playback_tests` | 6 | 0 |
| `phase4_color_graph_tests` | 11 | 0 |
| `phase5_audio_export_tests` | 8 | 0 |
| `phase6_formats_interchange_tests` | 14 | 0 |
| `phase7_plugins_assets_tests` | 9 | 0 |
| `phase8_stress_tests` | 1 | 0 |
| `real_media_preview_tests` | 10 | 0 |
| `step1_real_playback_tests` | 11 | 0 |
| `PrismLab` desktop unit tests | 0 | 0 |
| doctests (`nle_core`) | 0 | 0 |
| **Total** | **106** | **0** |

---

## 5. Manual app run — numbered steps (section 2.2)

**Executable:** `target\debug\PrismLab.exe` built by `cargo build -p nle-desktop --bin PrismLab` from the clean tree at `c0a7a0b`.
**Test media:** real H.264/AAC clip `test_clip.mp4` (478×850, 30 fps, 265 frames, stereo 48 kHz AAC) at `C:\Users\varun\AppData\Local\Temp\opencode\verify_media\test_clip.mp4`.
**Screenshots:** `docs/verification/` (12 files, referenced below).
**Drive method:** Windows UI automation (mouse/keyboard) against the running app at 1920×1200 physical resolution.

| Step | Action | Result | Notes | Screenshot |
|------|--------|--------|-------|------------|
| 0 | Build & launch app | ✅ PASS | Launched with `PRISMLAB_FFMPEG_DIR` set to the ffmpeg 9.1 essentials `bin` directory | — |
| 1 | Import a real video | ✅ PASS | Media page → folder `...\verify_media` → **Import Folder** → status `Imported 1 file(s): test_clip.mp4`; pool lists `[V] test_clip.mp4 478x850 h264 (High) 265f` | `01_import_real_video.png` |
| 2 | Add clip to timeline | ✅ PASS | Pool `Add` appended clip(s) to V1 + A1; `Ctrl+Z` undo returned to a single `test_clip.mp4` on V1+A1 with a real decoded frame in the viewer; redo/re-add exercised | `02_add_to_timeline.png` |
| 3 | Play with sound | ✅ PASS (meter/device path) | Selected clip, `Space` → playhead advanced `00:00:01:03` → `00:00:02:11`; Audio page L/R meters active with peaks `-25.4` → `-22.1 dBFS`; engine reports hardware device playback (`spawn_device_playback`, `is_audio_output_active`). Audible output itself cannot be objectively verified by an automated agent — only the device-output code path and moving meters are verified | `03a_playback_t1.png`, `03b_playback_t2.png`, `03c_audio_meters_playing.png` |
| 4 | Trim | ✅ PASS (with gap G3) | Edit inspector `L +1f` ×5 and `R −1f` ×10 → `Start: 4f Dur: 255f In: 4f`, timeline label `00:10`; thumbnails/viewer updated. Autosave showed only the **video** clip trimmed (audio clip remained `start=0 dur=203`) — see G3 | `04_trim.png` |
| 5 | Split | ✅ PASS (with gap G3) | Playhead frame 62 → `Split` button → 2 clips on V1: `test_clip.mp4 00:02` (start 4, dur 58, in 4) and `test_clip.mp4_B 00:08` (start 62, dur 196, in 62); undo/redo exercised and re-split rendered thumbnails correctly. Audio track was split at 62 (durations 62 / 203) rather than trimmed-then-split like video — see G3 | `05_split.png` |
| 6 | Grade | ✅ PASS | Color page, playhead stepped to frame 60 (`00:00:02:12`); dragging Contrast / Sat changed the grade (tested 1.98 / 2.00 then Reset → contrast 1.05 / sat 1.15); viewer and RGB Parade scope visibly updated | `06_grade.png` |
| 7 | Add a keyframe | ❌ **FAIL (UI gap)** | Edit page left **Keyframes** tab renders only static labels (`Transform, Opacity, Crop, Speed, Volume`) and Color page Keyframes tab has no add control; no keyframe-add control exists anywhere in the UI on this branch. Keyframe model/engine/export APIs exist and 7 model keyframe unit tests pass | `07_keyframes_tab_no_add_ui.png` |
| 8 | Export | ⚠️ **PARTIAL PASS (video-only)** | Deliver page, File Name `prismlab_verify`, Location `...\exports`, **Add to Render Queue** → job #1 `Running 4/265` → `40/265` at 63 s → `Done 265/265` (~6 min). Output `prismlab_verify.mp4` 32,320,701 bytes; `ffprobe`: h264 1920×1080 24/1, 265 frames, 11.041667 s, 23.4 Mbps, **no audio stream**. Extracted frame at 5 s shows real graded, pillarboxed content | `08a_export_running.png`, `08b_export_done.png`, `08c_export_frame_5s.png` |

`ffprobe` output for the exported file:

```
index=0
codec_name=h264
codec_type=video
width=1920
height=1080
r_frame_rate=24/1
nb_frames=265
format_name=mov,mp4,m4a,3gp,3g2,mj2
duration=11.041667
size=32320701
bit_rate=23417261
```

---

## 6. Defects / gaps observed (recorded, not fixed on this branch)

These are pre-existing PR #3 / Task 3 merge losses or limitations. Fixing them is outside the "make `main` compile and verify" scope of `fix/core-clean-build`; they are handed to the later section 12 branches.

| ID | Area | Observation | Evidence | Suggested branch |
|----|------|-------------|----------|------------------|
| G1 | Keyframes UI | No keyframe-add control anywhere in Edit / Color / Cut pages; Keyframes tabs are static labels | `07_keyframes_tab_no_add_ui.png`; `edit_page.rs` Task 3 version | keyframes & side panels branch |
| G2 | Export audio | `FfmpegEncoder` pipes raw video only (ffmpeg spawned with `-an`), so the default ffmpeg export path produces a silent MP4; audio muxing exists only in the WMF fallback (`build_windows_export_audio`) | `08b_export_done.png`; `ffprobe` shows video stream only; `export.rs` | stability / Deliver·playback branch |
| G3 | Linked A/V trim & split | Trimming/splitting the selected video clip does not apply the same trim/split to the linked audio clip (autosave: video clips `start=4 dur=58 in=4` / `start=62 dur=196 in=62`; audio clips `start=0 dur=62 in=0` / `start=62 dur=203 in=62`) | autosave JSON after step 5; `04_trim.png`, `05_split.png` | Edit/timeline branch |
| G4 | Transform drift | Selected video clip `Scale X` changed `1.00 → 0.90` between the trim and split checks without any visible transform interaction; persisted through undo and re-split (cause unidentified) | inspector crops of `28_trimmed`, `29_split`, `30_split_ok`, `34_split2_later`; autosave `scale_x=0.9` | stability branch |
| G5 | Export speed | Export of 265 frames at 1080p took ~6 minutes (~0.63 fps) in debug build | step 8 timeline | Deliver/playback branch |
| G6 | Repo hygiene | Second executable `nle-app` exists alongside `PrismLab`; hand-written status docs (`FINAL_STATUS.md`, `PROGRESS_SUMMARY.md`, `TASK3_FINAL_REPORT.md`) still tracked; **`docs/sources.md` is absent from `main` and its history** (clean-room rule kept: no Resolve files/assets opened, copied or branded); untracked build logs in local root; many stale branches | section 1 audit; `git ls-tree origin/main` | repo-single-executable / cleanup branches |
| G7 | CI workflow | `.github/workflows/ci.yml` is UTF-16 LE encoded, has duplicate `dtolnay/rust-toolchain` steps under `format`, and ends in invalid placeholder `runs-on: !matrix.os!` | `.github/workflows/ci.yml` | `ci/rust-build-test-pipeline` |
| G8 | Formatting | `cargo fmt --check` fails with a 12,872-line diff across the repo (pre-existing; baseline `main` 12,129 lines) | `06_fmt.txt` | `ci/rust-build-test-pipeline` / formatting pass |

---

## 7. Pull request & CI

- **PR #6:** https://github.com/varunkumar898/PrismLab/pull/6 — `fix/core-clean-build` → `main`, state `OPEN`, `MERGEABLE` / `CLEAN` (head at PR creation `0b874c3`; trailing report commits appended after).
- Commits on the branch:
  - `c0a7a0b` `fix(core): restore model and engine lost in Task 3 merge`
  - `6cfdff2` `docs(verification): record clean build and manual app run results`
  - `0b874c3` `docs(verification): note missing sources doc on main`
- **CI result on this PR: no checks reported** (`gh pr checks 6` → "no checks reported on the 'fix/core-clean-build' branch"; `statusCheckRollup: []`). Every push to the branch triggered an Actions run for `.github/workflows/ci.yml` (e.g. runs `52106598534`, `52106682484`, `52106752841`) that concluded **failure in 0s with zero jobs** — the same failure as on `main` (`52058324878`, `51992727379`). Cause: the workflow file on `main` is malformed (UTF-16 LE encoding, duplicate toolchain step, invalid `runs-on: !matrix.os!` placeholder; see G7). This is pre-existing and is the first item of the next branch (`ci/rust-build-test-pipeline`).
- Not merged: per section 13 the agent stops here and waits for approval.

---

## 8. Conclusion

| Gate | Result |
|------|--------|
| `cargo clean` | ✅ exit 0 |
| `cargo check --workspace --all-targets` | ✅ exit 0 (0 errors, 0 warnings) |
| `cargo clippy --workspace --all-targets -- -D warnings` | ✅ exit 0 (0 errors, 0 warnings) |
| `cargo test --workspace` | ✅ exit 0 (106 passed, 0 failed) |
| `cargo build -p nle-desktop --bin PrismLab` | ✅ exit 0 (`PrismLab.exe` built) |
| `cargo fmt --check` (supplementary) | ❌ exit 1 (pre-existing, 12,872-line diff) |
| Manual: import / add / play / trim / split / grade | ✅ PASS |
| Manual: add keyframe | ❌ FAIL — no UI control (G1) |
| Manual: export | ⚠️ PARTIAL — video renders correctly, no audio stream (G2) |

Next in section 12 order: `ci/rust-build-test-pipeline` (repair `.github/workflows/ci.yml`), then `chore/repo-single-executable`, then stability / keyframes / visuals / Fusion·Colour·Fairlight·titles / menus·Media·Deliver·playback·packaging, then final verification + generated `docs/STATUS.md` + release tag.
