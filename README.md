# PrismLab

Lightweight, pure-Rust non-linear video editor (`#![forbid(unsafe_code)]`) featuring a native `eframe`/`egui` desktop studio interface and a bounded-memory streaming media backend for 100GB+ files.

## Workspace Crates
- **`crates/nle-core`**: Timeline model, non-destructive undo/redo stack, keyboard shortcut engine, bounded `rayon` thread pool, `#[repr(C)]` FFI media decoder boundary, and `media_engine` (O(1)-memory `ChunkedFileSource`, `KeyframeIndex`, byte-budgeted LRU `FrameCache`, 8/10/12-bit & float descriptors, lossless `SmartStreamCopy` policy).
- **`crates/nle-desktop`**: Native desktop shell with centered 75% Project Manager, 13 top menus, monochrome vector icons, hover tooltips, neutral dark-slate palette, and 7 resizable workspace pages (**Media, Cut, Edit, Fusion, Color, Fairlight, Deliver**).

## Build & Verify

```powershell
cargo check --all-targets --offline
cargo clippy -p nle-core -p nle-desktop --all-targets --offline -- -D warnings
cargo test -p nle-core --all-targets --offline
cargo run -p nle-desktop --offline
```
