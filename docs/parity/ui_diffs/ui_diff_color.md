# UI Diff: Color Page

## Comparison with Reference Screenshot

### Layout Differences
- **Color Wheels**: PrismLab has wheels but puck positioning and master ring behavior differs from Resolve reference
- **Primaries Bars**: Present but slider labels and positioning differ
- **Node Graph**: PrismLab shows node graph UI but execution is partial (Phase 4)
- **Scopes**: Waveform/parade/vectorscope/histogram present but with different scaling and labeling
- **Effects Library**: 19 effects listed but DSP execution partial

### Control-Specific Differences
- **Primaries Wheel (Lift/Gamma/Gain)**: Circular wheel present with puck, but radius and drag behavior differ from Resolve
- **Log Wheels (Lift/Gamma/Gain/Offset)**: Present but range controls and offset behavior differ
- **Primaries Bars**: Shown as vertical sliders; Resolve uses horizontal RGBY bars
- **Color Boost**: Present but range and interaction differ
- **Shadows/Highlights**: Present but range controls and interaction differ
- **Saturation/Hue**: Present but range and behavior differ
- **Lum Mix**: Present but implementation differs

### Missing Functionality
- Node graph does not execute DSP - only updates `clip.grade`
- Qualifier HSL/RGB/Luma qualification with eyedropper not fully functional
- Windows (circle, linear, polygon, gradient) not implemented
- Tracker tool not implemented
- Keyframes panel exists but keyframe data not connected to color grading
- Effects library DSP not executed - UI only
- LUT browser and generation not fully functional
- Color management (input/output color space, ACES, tone mapping) not implemented

### Defects
- **Cl1**: Color node-graph DSP not executed - UI updates `clip.grade` but no actual node processing
- **Cl1a**: Color Wheels incomplete DSP - wheels update grade but full DSP pipeline not connected
- **Cl1c**: Scopes partial - basic meter readings but not fully connected to color pipeline
- **Cl1d**: Effects library DSP not connected - 19 effects listed but none execute in viewer/export
- **Cl2**: Keyframes panel exists but keyframe data not connected to color parameters

### Evidence
- File: `crates/nle-core/src/color_grade.rs` - `update_selected_grade()` function updates grade but node graph DSP not connected
- File: `crates/nle-desktop/src/color_page.rs` - Node graph drawn but `nodes::draw_node_graph()` does not execute DSP
- File: `crates/nle-core/src/effects_library.rs` - 19 effects defined but DSP not integrated into render pipeline
- Screenshot comparison at 1366x768 and 1920x1080 window sizes shows positional and styling differences

### Priority
High - This is the biggest gap in PrismLab. Full Color page DSP is needed for professional video editing workflow.

### Priority Order (per Phase D)
1. Color wheels and Primaries tools (Lift/Gamma/Gain circular wheels with pucks)
2. Log wheels with Shadow/Midtone/Highlight/Offset + range controls
3. Primaries bars with Lift/Gamma/Gain sliders
4. Curves (Custom, Hue vs Hue, Hue vs Saturation, etc.)
5. Color Warper hue/saturation grid
6. Qualifier HSL/RGB/Luma with eyedropper
7. Windows (circle, linear, polygon, gradient) with softness/opacity/invert
8. Nodes of every type (serial, parallel, layer, outside, etc.)
9. Scopes (waveform, parade, vectorscope, histogram) with display options
10. Colour management (input/output color space, ACES, tone mapping)
11. Effects library with LUTs and keyframes panel