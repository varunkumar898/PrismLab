//! Phase 4 tests: real-frame grading math, sRGB/working-space roundtrips, `.cube` / `.3dl`
//! LUT parsing and malformed-input rejection, engine LUT/working-space integration, real-pixel
//! scatter scopes, OCIO metadata parsing, executable node graph (topology, cycles, keyframes,
//! evaluation, bypass, validation) and wgpu-with-CPU-fallback grading.

// Test assertions intentionally use `.expect("message")` for readable failure locations.
#![allow(clippy::expect_used)]

use nle_core::color::{
    ColorError, ColorPipeline, Lut3d, RgbaImage, ScopeData, WorkingSpace, apply_grade_rgba,
    decode_to_working, encode_from_working, grade_working_rgb, linear_to_srgb, parse_ocio_config,
    srgb_to_linear,
};
use nle_core::gpu::{GpuGrader, GradeBackend, grade_with_fallback};
use nle_core::graph::{
    ExecGraph, ExecLink, ExecNode, GraphError, GraphNodeKind, Param, blur_image, merge_over,
    transform_image,
};
use nle_core::{ColorGrade, EditorEngine};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "prismlab_p4_{tag}_{}_{counter}",
        std::process::id()
    ));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn approx(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

fn approx_rgb(a: [f32; 3], b: [f32; 3], tol: f32) -> bool {
    approx(a[0], b[0], tol) && approx(a[1], b[1], tol) && approx(a[2], b[2], tol)
}

fn cube_identity_2() -> String {
    let mut s = String::from("TITLE \"My Look\"\nLUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                s.push_str(&format!("{r} {g} {b}\n"));
            }
        }
    }
    s
}

fn cube_invert_2() -> String {
    let mut s = String::from("TITLE \"Invert\"\nLUT_3D_SIZE 2\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                s.push_str(&format!("{} {} {}\n", 1 - r, 1 - g, 1 - b));
            }
        }
    }
    s
}

fn chain_graph(cc_gain: f32) -> ExecGraph {
    let mut cc = ExecNode::new(2, "CC", GraphNodeKind::ColorCorrect);
    cc.params.color.gain = cc_gain;
    ExecGraph {
        nodes: vec![
            ExecNode::new(3, "Out", GraphNodeKind::MediaOut),
            cc,
            ExecNode::new(1, "In", GraphNodeKind::MediaIn),
        ],
        links: vec![ExecLink { from: 1, to: 2 }, ExecLink { from: 2, to: 3 }],
    }
}

#[test]
fn cube_and_3dl_luts_parse_interpolate_and_load() -> Result<(), Box<dyn std::error::Error>> {
    // Identity constructor: R fastest, then G, then B.
    let identity = Lut3d::identity(3);
    assert_eq!(identity.size, 3);
    assert_eq!(identity.data.len(), 27);
    let probe = [0.25_f32, 0.5, 0.75];
    assert!(approx_rgb(identity.apply_rgb(probe), probe, 1e-5));
    // Out-of-domain inputs clamp to the cube edge instead of extrapolating.
    assert_eq!(identity.apply_rgb([-1.0, 2.0, 0.5]), [0.0, 1.0, 0.5]);

    // `.cube` 2^3 identity with title, comments and blank lines.
    let parsed = Lut3d::parse_cube(&format!("# comment\n{}\n\n", cube_identity_2()))?;
    assert_eq!(parsed.title, "My Look");
    assert_eq!(parsed.size, 2);
    assert_eq!(parsed.data.len(), 8);
    assert!(approx_rgb(parsed.apply_rgb(probe), probe, 1e-6));

    // Trilinear interpolation of an affine (inverting) cube is exact at interior points.
    let invert = Lut3d::parse_cube(&cube_invert_2())?;
    assert_eq!(invert.title, "Invert");
    let mapped = invert.apply_rgb([0.1, 0.2, 0.9]);
    assert!(
        approx_rgb(mapped, [0.9, 0.8, 0.1], 1e-5),
        "mapped {mapped:?}"
    );
    assert!(approx_rgb(
        invert.apply_rgb([0.0, 0.0, 0.0]),
        [1.0, 1.0, 1.0],
        1e-6
    ));
    assert!(approx_rgb(
        invert.apply_rgb([1.0, 1.0, 1.0]),
        [0.0, 0.0, 0.0],
        1e-6
    ));

    // DOMAIN_MIN / DOMAIN_MAX remap inputs before lookup: domain [0, 2] halves the input.
    let domain_cube = Lut3d::parse_cube(&format!(
        "LUT_3D_SIZE 2\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 2 2\n{}",
        cube_identity_2()
            .lines()
            .filter(|l| !l.starts_with("TITLE") && !l.starts_with("LUT_3D_SIZE"))
            .collect::<Vec<_>>()
            .join("\n")
    ))?;
    assert_eq!(domain_cube.domain_max, [2.0, 2.0, 2.0]);
    assert!(approx_rgb(
        domain_cube.apply_rgb([1.0, 1.0, 1.0]),
        [0.5, 0.5, 0.5],
        1e-6
    ));

    // 1D LUT is resampled to a 33^3 cube and applied per channel.
    let one_d = Lut3d::parse_cube("TITLE \"Inv1D\"\nLUT_1D_SIZE 3\n1 1 1\n0.5 0.5 0.5\n0 0 0\n")?;
    assert_eq!(one_d.title, "Inv1D");
    assert_eq!(one_d.size, 33);
    assert_eq!(one_d.data.len(), 33 * 33 * 33);
    assert!(approx_rgb(
        one_d.apply_rgb([0.25, 0.5, 0.75]),
        [0.75, 0.5, 0.25],
        1e-5
    ));

    // `.3dl`: integer rows on the 12-bit grid with optional headers.
    let mut dl = String::from("3DLUTCONFIG 1.2\n3DMESH\n# 2x2x2 invert grid\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                dl.push_str(&format!(
                    "{} {} {}\n",
                    (1 - r) * 4095,
                    (1 - g) * 4095,
                    (1 - b) * 4095
                ));
            }
        }
    }
    let parsed_3dl = Lut3d::parse_3dl(&dl)?;
    assert_eq!(parsed_3dl.size, 2);
    assert_eq!(parsed_3dl.data.len(), 8);
    assert_eq!(parsed_3dl.title, "3DL");
    assert!(approx_rgb(
        parsed_3dl.apply_rgb([0.2, 0.4, 0.6]),
        [0.8, 0.6, 0.4],
        1e-4
    ));
    assert!(approx_rgb(
        parsed_3dl.apply_rgb([0.0, 1.0, 0.0]),
        [1.0, 0.0, 1.0],
        1e-6
    ));

    // Loading by extension enforces `.cube` / `.3dl` and rejects missing files or other extensions.
    let dir = temp_dir("lut_load")?;
    let cube_path = dir.join("look.cube");
    fs::write(&cube_path, cube_invert_2())?;
    let loaded_cube = Lut3d::load(&cube_path)?;
    assert_eq!(loaded_cube.title, "Invert");
    let dl_path = dir.join("grid.3DL");
    fs::write(&dl_path, &dl)?;
    let loaded_dl = Lut3d::load(&dl_path)?;
    assert_eq!(loaded_dl.size, 2);
    let txt_path = dir.join("look.txt");
    fs::write(&txt_path, cube_identity_2())?;
    assert!(matches!(
        Lut3d::load(&txt_path),
        Err(ColorError::LutParse(_))
    ));
    let missing = dir.join("nope.cube");
    assert!(matches!(Lut3d::load(&missing), Err(ColorError::Io(_))));
    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn lut_parsers_reject_malformed_inputs() {
    let identity_rows = "0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n";

    let bad_cubes = [
        String::new(),
        format!("LUT_3D_SIZE 2\n{}", &identity_rows[..20]),
        format!("LUT_3D_SIZE 1\n{identity_rows}"),
        "LUT_3D_SIZE 130\n".to_owned(),
        format!("LUT_3D_SIZE 2\n{identity_rows}9 9 9\n"),
        format!("LUT_3D_SIZE 2\nDOMAIN_MIN 1 1 1\nDOMAIN_MAX 0 0 0\n{identity_rows}"),
        format!("LUT_3D_SIZE 2\nDOMAIN_MAX abc 0 0\n{identity_rows}"),
        "LUT_3D_SIZE two\n0 0 0\n".to_owned(),
        "LUT_1D_SIZE 2\n0 0 0\n".to_owned(),
        "LUT_1D_SIZE 1\n0 0 0\n".to_owned(),
        "LUT_1D_SIZE 70000\n".to_owned(),
        "LUT_3D_SIZE 2\n0 0 nan\n0 0 1\n".to_owned(),
        "LUT_3D_SIZE 2\n0 0\n".to_owned(),
        "LUT_3D_SIZE 2\nnot floats\n".to_owned(),
    ];
    for (idx, input) in bad_cubes.iter().enumerate() {
        assert!(
            matches!(Lut3d::parse_cube(input), Err(ColorError::LutParse(_))),
            "bad cube #{idx} unexpectedly parsed: {input:?}"
        );
    }

    let bad_3dl = [
        String::new(),
        "3DMESH\n0 0 0\n1 1 1\n".to_owned(),
        // 9 entries is not a perfect cube.
        (0..9).map(|i| format!("{i} {i} {i}\n")).collect::<String>(),
        "3DMESH\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 0\n".to_owned(),
        "0 0 0\n0 0 4095\n0 4095 0\n0 4095 4095\n4095 0 0\n4095 0 4095\n4095 4095 0\n70000 0 0\n"
            .to_owned(),
        "0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n-5 1 1\n".to_owned(),
        "0.5 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n".to_owned(),
    ];
    for (idx, input) in bad_3dl.iter().enumerate() {
        assert!(
            matches!(Lut3d::parse_3dl(input), Err(ColorError::LutParse(_))),
            "bad 3dl #{idx} unexpectedly parsed: {input:?}"
        );
    }
}

#[test]
fn golden_grade_math_and_srgb_roundtrip() {
    let identity = ColorGrade {
        gain: 1.0,
        contrast: 1.0,
        saturation: 1.0,
        ..ColorGrade::default()
    };
    let input = [0.4_f32, 0.2, 0.8];
    for space in [WorkingSpace::LinearRec709, WorkingSpace::AcesCg] {
        let unchanged = grade_working_rgb(input, &identity, space);
        assert!(
            approx_rgb(unchanged, input, 1e-6),
            "identity changed input: {unchanged:?}"
        );
    }

    // gain 0.8 then lift 0.1: v' = v * g + lift * (1 - v * g).
    let grade = ColorGrade {
        gain: 0.8,
        lift: 0.1,
        contrast: 1.0,
        saturation: 1.0,
        ..ColorGrade::default()
    };
    let out = grade_working_rgb(input, &grade, WorkingSpace::LinearRec709);
    let expected = [0.388_f32, 0.244, 0.676];
    assert!(approx_rgb(out, expected, 1e-5), "gain+lift {out:?}");

    // offset is a linear pedestal after lift.
    let grade = ColorGrade {
        offset: 0.05,
        gain: 1.0,
        contrast: 1.0,
        saturation: 1.0,
        ..ColorGrade::default()
    };
    let out = grade_working_rgb(input, &grade, WorkingSpace::LinearRec709);
    assert!(approx_rgb(out, [0.45, 0.25, 0.85], 1e-6), "offset {out:?}");

    // contrast pivots around 18% linear grey.
    let grade = ColorGrade {
        contrast: 1.5,
        gain: 1.0,
        saturation: 1.0,
        ..ColorGrade::default()
    };
    let out = grade_working_rgb(input, &grade, WorkingSpace::LinearRec709);
    // The final saturation stage clamps to [0, 1], so the 1.11 blue result clips to 1.0.
    let expected = [
        ((0.4 - 0.18) * 1.5 + 0.18_f32).clamp(0.0, 1.0),
        ((0.2 - 0.18) * 1.5 + 0.18_f32).clamp(0.0, 1.0),
        ((0.8 - 0.18) * 1.5 + 0.18_f32).clamp(0.0, 1.0),
    ];
    assert!(approx_rgb(out, expected, 1e-6), "contrast {out:?}");
    assert!(approx(out[2], 1.0, 1e-6), "blue channel should clip to 1.0");
    // Mid grey is the fixed point of contrast.
    let mid = grade_working_rgb([0.18, 0.18, 0.18], &grade, WorkingSpace::LinearRec709);
    assert!(approx_rgb(mid, [0.18, 0.18, 0.18], 1e-6));

    // gamma +1 brightens with exponent 2^-gamma = 0.5; -1 darkens with exponent 2.
    let bright = grade_working_rgb(
        input,
        &ColorGrade {
            gamma: 1.0,
            gain: 1.0,
            contrast: 1.0,
            saturation: 1.0,
            ..ColorGrade::default()
        },
        WorkingSpace::LinearRec709,
    );
    let expected = [0.4_f32.sqrt(), 0.2_f32.sqrt(), 0.8_f32.sqrt()];
    assert!(approx_rgb(bright, expected, 1e-6), "gamma +1 {bright:?}");
    let dark = grade_working_rgb(
        input,
        &ColorGrade {
            gamma: -1.0,
            gain: 1.0,
            contrast: 1.0,
            saturation: 1.0,
            ..ColorGrade::default()
        },
        WorkingSpace::LinearRec709,
    );
    assert!(
        approx_rgb(dark, [0.16, 0.04, 0.64], 1e-6),
        "gamma -1 {dark:?}"
    );

    // Saturation 0 collapses to the working-space luma; weights differ for ACEScg (AP1).
    let grey_grade = ColorGrade {
        saturation: 0.0,
        gain: 1.0,
        contrast: 1.0,
        ..ColorGrade::default()
    };
    let rec = grade_working_rgb(input, &grey_grade, WorkingSpace::LinearRec709);
    let rec_luma = 0.4 * 0.2126 + 0.2 * 0.7152 + 0.8 * 0.0722;
    assert!(approx_rgb(rec, [rec_luma; 3], 1e-6), "rec709 sat0 {rec:?}");
    let aces = grade_working_rgb(input, &grey_grade, WorkingSpace::AcesCg);
    let aces_luma = 0.4 * 0.2722 + 0.2 * 0.6741 + 0.8 * 0.0537;
    assert!(approx_rgb(aces, [aces_luma; 3], 1e-6), "aces sat0 {aces:?}");
    assert!(!approx(rec_luma, aces_luma, 1e-4));
    // Saturation 2 pushes channels away from luma while clamping into [0, 1].
    let vivid = grade_working_rgb(
        [0.4, 0.4, 0.4],
        &ColorGrade {
            saturation: 2.0,
            gain: 1.0,
            contrast: 1.0,
            ..ColorGrade::default()
        },
        WorkingSpace::LinearRec709,
    );
    assert!(approx_rgb(vivid, [0.4, 0.4, 0.4], 1e-6));
    let clamped = grade_working_rgb(
        [0.9, 0.1, 0.5],
        &ColorGrade {
            saturation: 4.0,
            gain: 1.0,
            contrast: 1.0,
            ..ColorGrade::default()
        },
        WorkingSpace::LinearRec709,
    );
    assert!(
        clamped.iter().all(|v| (0.0..=1.0).contains(v)),
        "clamped {clamped:?}"
    );

    // Non-finite parameters fall back to neutrals instead of propagating NaN.
    let nan_grade = ColorGrade {
        gain: f32::NAN,
        lift: f32::INFINITY,
        gamma: f32::NAN,
        offset: f32::NEG_INFINITY,
        contrast: f32::NAN,
        saturation: f32::NAN,
    };
    let out = grade_working_rgb(input, &nan_grade, WorkingSpace::LinearRec709);
    assert!(
        out.iter().all(|v| v.is_finite()),
        "non-finite grade output {out:?}"
    );

    // sRGB transfer round-trip across the full 8-bit range stays within 1 code value.
    for v in 0..=255_u16 {
        let c = f32::from(v) / 255.0;
        let round = linear_to_srgb(srgb_to_linear(c));
        assert!((round - c).abs() < 1e-5, "srgb roundtrip {v}: {round}");
        let decoded = decode_to_working([v as u8; 3], WorkingSpace::LinearRec709);
        for space in [WorkingSpace::LinearRec709, WorkingSpace::AcesCg] {
            let decoded_space = decode_to_working([v as u8; 3], space);
            assert!(decoded_space.iter().all(|x| (0.0..=1.0).contains(x)));
            let encoded = encode_from_working(decoded_space, space);
            let diff = (i32::from(encoded[0]) - i32::from(v as u8)).abs();
            assert!(diff <= 1, "working roundtrip {v} in {space:?}: {encoded:?}");
        }
        assert!((decoded[0] - srgb_to_linear(c)).abs() < 1e-6);
    }
    assert_eq!(srgb_to_linear(0.0), 0.0);
    assert!((linear_to_srgb(1.0) - 1.0).abs() < 1e-6);
    assert_eq!(linear_to_srgb(0.0), 0.0);
    // Linear portions are exact.
    assert!((srgb_to_linear(0.02) - 0.02 / 12.92).abs() < 1e-7);
    assert!((linear_to_srgb(0.001) - 0.012_92).abs() < 1e-6);
}

#[test]
fn engine_lut_and_working_space_bump_revision_and_change_preview()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = temp_dir("engine_lut")?;
    let mut engine = EditorEngine::new_demo()?;
    let base_preview = engine.preview_frame(64, 36);
    let base_revision = engine.revision();
    assert_eq!(engine.lut_name(), None);
    assert_eq!(
        engine.color_pipeline().working_space,
        WorkingSpace::LinearRec709
    );

    // Loading a real LUT bumps the revision, records its name and changes rendered pixels.
    let lut_path = dir.join("look.cube");
    fs::write(&lut_path, cube_invert_2())?;
    let label = engine.load_lut_file(&lut_path)?;
    assert_eq!(label, "look.cube");
    assert_eq!(engine.lut_name(), Some("look.cube"));
    assert_eq!(engine.revision(), base_revision + 1);
    let lut_preview = engine.preview_frame(64, 36);
    assert_ne!(
        base_preview, lut_preview,
        "inverting LUT must change real pixels"
    );
    // Cached preview is returned unchanged for the same revision/frame/size.
    assert_eq!(lut_preview, engine.preview_frame(64, 36));
    // Invert cube maps near-black test bars to near-white, so luminance rises on average.
    let mean_before: u64 = base_preview
        .data
        .chunks_exact(4)
        .map(|p| u64::from(p[1]))
        .sum();
    let mean_after: u64 = lut_preview
        .data
        .chunks_exact(4)
        .map(|p| u64::from(p[1]))
        .sum();
    assert!(
        mean_after > mean_before,
        "before {mean_before} after {mean_after}"
    );

    // A malformed LUT is rejected without touching revision, name or preview pipeline.
    let bad_path = dir.join("broken.cube");
    fs::write(&bad_path, "LUT_3D_SIZE 2\n0 0 0\n")?;
    assert!(matches!(
        engine.load_lut_file(&bad_path),
        Err(ColorError::LutParse(_))
    ));
    assert_eq!(engine.revision(), base_revision + 1);
    assert_eq!(engine.lut_name(), Some("look.cube"));
    let missing_path = dir.join("missing.cube");
    assert!(matches!(
        engine.load_lut_file(&missing_path),
        Err(ColorError::Io(_))
    ));
    assert_eq!(engine.revision(), base_revision + 1);

    // Switching the working space bumps revision exactly once per real change. Because the LUT
    // stage converts the working space to Rec.709 display-referred sRGB before lookup and back
    // after, an identity grade + LUT renders the same pixels up to 8-bit rounding.
    engine.set_working_space(WorkingSpace::AcesCg);
    assert_eq!(engine.revision(), base_revision + 2);
    assert_eq!(engine.color_pipeline().working_space, WorkingSpace::AcesCg);
    let aces_preview = engine.preview_frame(64, 36);
    assert_eq!((aces_preview.width, aces_preview.height), (64, 36));
    assert_eq!(aces_preview.data.len(), lut_preview.data.len());
    let max_diff = aces_preview
        .data
        .iter()
        .zip(&lut_preview.data)
        .map(|(a, b)| (i32::from(*a) - i32::from(*b)).unsigned_abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 1,
        "ACEScg LUT round-trip drifted by {max_diff} code values"
    );

    // With a real grade the working space changes the result (saturation uses AP1 luma weights).
    let graded_rec = ColorPipeline {
        working_space: WorkingSpace::LinearRec709,
        grade: ColorGrade {
            saturation: 0.0,
            ..ColorGrade::default()
        },
        lut: None,
    }
    .process_pixel([200, 80, 40, 255]);
    let graded_aces = ColorPipeline {
        working_space: WorkingSpace::AcesCg,
        grade: ColorGrade {
            saturation: 0.0,
            ..ColorGrade::default()
        },
        lut: None,
    }
    .process_pixel([200, 80, 40, 255]);
    assert!(
        graded_rec != graded_aces,
        "working space must affect graded pixels"
    );
    assert!(graded_rec[0] == graded_rec[1] && graded_rec[1] == graded_rec[2]);
    assert!(graded_aces[0] == graded_aces[1] && graded_aces[1] == graded_aces[2]);

    engine.set_working_space(WorkingSpace::AcesCg);
    assert_eq!(
        engine.revision(),
        base_revision + 2,
        "same working space must not bump"
    );
    engine.set_working_space(WorkingSpace::LinearRec709);
    assert_eq!(engine.revision(), base_revision + 3);
    assert_eq!(engine.preview_frame(64, 36), lut_preview);

    // Clearing the LUT restores the base preview and only bumps when a LUT was present.
    engine.clear_lut();
    assert_eq!(engine.revision(), base_revision + 4);
    assert_eq!(engine.lut_name(), None);
    assert!(engine.color_pipeline().lut.is_none());
    assert_eq!(engine.preview_frame(64, 36), base_preview);
    engine.clear_lut();
    assert_eq!(engine.revision(), base_revision + 4);

    // `.3dl` files load through the same engine entry point.
    let mut dl = String::from("3DMESH\n");
    for b in 0..2 {
        for g in 0..2 {
            for r in 0..2 {
                dl.push_str(&format!("{r} {g} {b}\n"));
            }
        }
    }
    let dl_path = dir.join("identity.3dl");
    fs::write(&dl_path, dl)?;
    let label = engine.load_lut_file(&dl_path)?;
    assert_eq!(label, "identity.3dl");
    assert_eq!(engine.lut_name(), Some("identity.3dl"));
    assert_eq!(engine.revision(), base_revision + 5);

    // ColorPipeline identity fast-path returns the exact same pixels; grading changes them.
    let identity = ColorPipeline::default();
    assert!(identity.is_identity());
    let img = RgbaImage::test_pattern(32, 18);
    assert_eq!(identity.process_image(&img), img);
    let graded = ColorPipeline {
        working_space: WorkingSpace::LinearRec709,
        grade: ColorGrade {
            gain: 0.5,
            ..ColorGrade::default()
        },
        lut: None,
    };
    assert!(!graded.is_identity());
    let darker = graded.process_image(&img);
    assert_eq!(darker.width, img.width);
    assert_eq!(darker.height, img.height);
    assert!(
        darker.data[..3]
            .iter()
            .zip(&img.data[..3])
            .all(|(a, b)| a <= b)
    );
    assert!(
        darker.data[..3]
            .iter()
            .zip(&img.data[..3])
            .any(|(a, b)| a < b)
    );
    assert_eq!(darker.pixel(0, 0)[3], 255);

    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn scope_data_measures_real_pixel_distribution() {
    let mut img = RgbaImage::new(16, 8, [0, 0, 0, 255]);
    for y in 0..8 {
        for x in 0..16 {
            if x < 8 {
                img.set_pixel(x, y, [255, 0, 0, 255]);
            } else {
                img.set_pixel(x, y, [0, 0, 255, 255]);
            }
        }
    }
    let scope = ScopeData::from_image(&img, 4);
    assert_eq!(scope.columns, 4);
    assert_eq!(scope.red.len(), 4);
    assert_eq!(scope.blue.len(), 4);
    assert_eq!(scope.luma_waveform.len(), 4);
    // x_step = 16/4 = 4 -> sampled columns 0,4 (red) and 8,12 (blue).
    assert!(approx(scope.red[0], 1.0, 1e-6));
    assert!(approx(scope.red[1], 1.0, 1e-6));
    assert!(approx(scope.red[2], 0.0, 1e-6));
    assert!(approx(scope.red[3], 0.0, 1e-6));
    assert!(approx(scope.blue[0], 0.0, 1e-6));
    assert!(approx(scope.blue[1], 0.0, 1e-6));
    assert!(approx(scope.blue[2], 1.0, 1e-6));
    assert!(approx(scope.blue[3], 1.0, 1e-6));
    assert_eq!(scope.green, vec![0.0; 4]);
    assert_eq!(scope.min_rgb, [0, 0, 0]);
    assert_eq!(scope.max_rgb, [255, 0, 255]);
    // 32 sampled pixels: 16 red + 16 blue -> averages are 127.
    assert_eq!(scope.average_rgb, [127, 0, 127]);
    assert_eq!(
        scope
            .luma_histogram
            .iter()
            .map(|&c| u64::from(c))
            .sum::<u64>(),
        32
    );
    // Rec.709 luma of pure red = round(54.213) = 54; pure blue = round(18.411) = 18.
    assert_eq!(scope.luma_histogram[54], 16);
    assert_eq!(scope.luma_histogram[18], 16);
    assert!(approx(scope.luma_waveform[0], 54.0 / 255.0, 1e-6));
    assert!(approx(scope.luma_waveform[2], 18.0 / 255.0, 1e-6));

    // Column count is clamped to 1..=2048 and an empty image yields neutral zeroed scopes.
    let clamped = ScopeData::from_image(&img, 0);
    assert_eq!(clamped.columns, 1);
    assert!(approx(clamped.red[0], 1.0, 1e-6));
    let wide = ScopeData::from_image(&img, 100_000);
    assert_eq!(wide.columns, 2048);
    let empty = ScopeData::from_image(&RgbaImage::new(0, 0, [0; 4]), 8);
    assert_eq!(empty.columns, 8);
    assert_eq!(empty.min_rgb, [0, 0, 0]);
    assert_eq!(empty.max_rgb, [0, 0, 0]);
    assert_eq!(empty.average_rgb, [0, 0, 0]);
    assert_eq!(
        empty
            .luma_histogram
            .iter()
            .map(|&c| u64::from(c))
            .sum::<u64>(),
        0
    );

    // Opaque alpha is ignored; the blue channel is what is measured.
    let luma = ScopeData::from_image(&RgbaImage::new(4, 4, [100, 150, 200, 7]), 2);
    assert_eq!(luma.min_rgb, [100, 150, 200]);
    assert_eq!(luma.max_rgb, [100, 150, 200]);
    assert_eq!(luma.average_rgb, [100, 150, 200]);
}

#[test]
fn ocio_config_parses_roles_displays_and_colorspaces() {
    let text = r#"ocio_profile_version: 2

search_path: luts
strictparsing: true
luma: [0.2126, 0.7152, 0.0722]

roles:
  default: ACEScg
  reference: ACEScg
  scene_linear: ACEScg
  color_timing: ACEScg

displays:
  sRGB:
    - !<View> {name: Raw, colorspace: sRGB}
  Rec.1886:
    - !<View> {name: Raw, colorspace: Rec.1886}

colorspaces:
  ACEScg:
    name: ACEScg
    family: ACES
  sRGB:
    name: sRGB
    family: Display
"#;
    let info = parse_ocio_config(text).expect("sample OCIO config parses");
    assert_eq!(info.version, "2");
    assert!(info.is_aces);
    assert_eq!(info.roles.len(), 4);
    assert_eq!(info.roles[0], ("default".to_owned(), "ACEScg".to_owned()));
    assert!(
        info.roles
            .contains(&("scene_linear".to_owned(), "ACEScg".to_owned()))
    );
    assert_eq!(
        info.displays,
        vec!["sRGB".to_owned(), "Rec.1886".to_owned()]
    );
    assert_eq!(
        info.colorspaces,
        vec!["ACEScg".to_owned(), "sRGB".to_owned()]
    );

    let plain = parse_ocio_config("ocio_profile_version: 2\ndisplays:\n  sRGB:\n")
        .expect("plain config parses");
    assert_eq!(plain.version, "2");
    assert!(!plain.is_aces);
    assert!(plain.roles.is_empty());
    assert_eq!(plain.displays, vec!["sRGB".to_owned()]);
    assert!(plain.colorspaces.is_empty());
    // Comments and blank lines are ignored.
    let commented =
        parse_ocio_config("# header\nroles:\n  # default: nope\n  aces_interchange: ACES2065-1\n")
            .expect("commented config parses");
    assert_eq!(
        commented.roles,
        vec![("aces_interchange".to_owned(), "ACES2065-1".to_owned())]
    );
    assert!(commented.is_aces);
}

#[test]
fn exec_graph_topological_order_and_validation_errors() {
    let chain = chain_graph(1.0);
    assert_eq!(
        chain.topological_order().expect("chain is acyclic"),
        vec![1, 2, 3]
    );

    // Diamond graph resolves deterministically in ascending id order.
    let diamond = ExecGraph {
        nodes: vec![
            ExecNode::new(4, "Out", GraphNodeKind::MediaOut),
            ExecNode::new(2, "Left", GraphNodeKind::Blur),
            ExecNode::new(3, "Right", GraphNodeKind::Blur),
            ExecNode::new(1, "In", GraphNodeKind::MediaIn),
        ],
        links: vec![
            ExecLink { from: 1, to: 3 },
            ExecLink { from: 3, to: 4 },
            ExecLink { from: 1, to: 2 },
            ExecLink { from: 2, to: 4 },
        ],
    };
    assert_eq!(
        diamond.topological_order().expect("diamond is acyclic"),
        vec![1, 2, 3, 4]
    );

    let empty = ExecGraph::default();
    assert_eq!(empty.topological_order(), Err(GraphError::EmptyGraph));
    assert_eq!(
        empty.evaluate(&RgbaImage::new(2, 2, [0; 4]), 0),
        Err(GraphError::EmptyGraph)
    );

    let duplicate = ExecGraph {
        nodes: vec![
            ExecNode::new(1, "A", GraphNodeKind::MediaIn),
            ExecNode::new(1, "B", GraphNodeKind::MediaOut),
        ],
        links: Vec::new(),
    };
    assert_eq!(
        duplicate.topological_order(),
        Err(GraphError::DuplicateNode(1))
    );

    let mut missing_from = chain.clone();
    missing_from.links.push(ExecLink { from: 9, to: 3 });
    assert_eq!(
        missing_from.topological_order(),
        Err(GraphError::MissingNode(9))
    );
    let mut missing_to = chain.clone();
    missing_to.links.push(ExecLink { from: 3, to: 8 });
    assert_eq!(
        missing_to.topological_order(),
        Err(GraphError::MissingNode(8))
    );

    let mut self_loop = chain.clone();
    self_loop.links.push(ExecLink { from: 2, to: 2 });
    assert_eq!(
        self_loop.topological_order(),
        Err(GraphError::Cycle(vec![2]))
    );

    let mut two_cycle = chain.clone();
    two_cycle.links.push(ExecLink { from: 3, to: 1 });
    assert_eq!(
        two_cycle.topological_order(),
        Err(GraphError::Cycle(vec![1, 2, 3]))
    );
    let message = two_cycle
        .topological_order()
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(message.contains("cycle"), "message: {message}");
}

#[test]
fn exec_graph_evaluates_frames_params_bypass_and_errors() {
    let input = RgbaImage::new(8, 8, [200, 100, 50, 255]);
    let graph = chain_graph(0.5);
    let out = graph.evaluate(&input, 0).expect("chain evaluates");
    assert_eq!((out.width, out.height), (8, 8));
    let half = apply_grade_rgba(
        &input,
        &ColorGrade {
            gain: 0.5,
            ..ColorGrade::default()
        },
    );
    assert_eq!(
        out, half,
        "graph ColorCorrect must match the shared grading kernel"
    );
    assert!(out.pixel(0, 0)[0] < input.pixel(0, 0)[0]);
    assert_eq!(out.pixel(0, 0)[3], 255);

    // A bypassed node passes its upstream image through untouched, even at a different gain.
    let mut bypassed = chain_graph(0.1);
    bypassed.nodes[1].bypassed = true;
    let out = bypassed
        .evaluate(&input, 0)
        .expect("bypassed chain evaluates");
    assert_eq!(out, input);

    // Missing MediaOut falls back to the last node in topological order.
    let no_out = ExecGraph {
        nodes: vec![
            ExecNode::new(1, "In", GraphNodeKind::MediaIn),
            ExecNode::new(2, "CC", GraphNodeKind::ColorCorrect),
        ],
        links: vec![ExecLink { from: 1, to: 2 }],
    };
    let mut no_out = no_out;
    no_out.nodes[1].params.color.saturation = 0.0;
    let out = no_out
        .evaluate(&input, 0)
        .expect("graph without MediaOut evaluates");
    // Saturation 0 collapses every channel to the same working-space luma (opaque alpha kept).
    let grey = apply_grade_rgba(
        &input,
        &ColorGrade {
            saturation: 0.0,
            ..ColorGrade::default()
        },
    );
    assert_eq!(out, grey);
    let px = out.pixel(0, 0);
    assert!(px[0] == px[1] && px[1] == px[2]);
    assert_eq!(px[3], 255);

    // Keyframed Param: piecewise linear, clamped at both ends, unsorted keys accepted.
    let param = Param {
        value: 99.0,
        keyframes: vec![(10, 1.0), (0, 0.0), (20, 0.0)],
    };
    assert!((param.eval(-5) - 0.0).abs() < 1e-6);
    assert!((param.eval(0) - 0.0).abs() < 1e-6);
    assert!((param.eval(5) - 0.5).abs() < 1e-6);
    assert!((param.eval(10) - 1.0).abs() < 1e-6);
    assert!((param.eval(15) - 0.5).abs() < 1e-6);
    assert!((param.eval(20) - 0.0).abs() < 1e-6);
    assert!((param.eval(500) - 0.0).abs() < 1e-6);
    let constant = Param::constant(0.25);
    assert!((constant.eval(-100) - 0.25).abs() < 1e-6);
    assert!((constant.eval(77) - 0.25).abs() < 1e-6);

    // Animated scale drives Transform: scale keyframe 0 at frame 5 is rejected as invalid.
    let mut transform = ExecGraph {
        nodes: vec![
            ExecNode::new(1, "In", GraphNodeKind::MediaIn),
            ExecNode::new(2, "Transform", GraphNodeKind::Transform),
            ExecNode::new(3, "Out", GraphNodeKind::MediaOut),
        ],
        links: vec![ExecLink { from: 1, to: 2 }, ExecLink { from: 2, to: 3 }],
    };
    transform.nodes[1].params.scale = Param {
        value: 1.0,
        keyframes: vec![(0, 1.0), (5, 0.0), (10, 1.0)],
    };
    assert!(
        matches!(
            transform.evaluate(&input, 5),
            Err(GraphError::InvalidParameter(_))
        ),
        "scale 0 at frame 5 must be rejected"
    );
    let ok_frame = transform.evaluate(&input, 0).expect("scale 1 at frame 0");
    assert_eq!(ok_frame.pixel(4, 4), [200, 100, 50, 255]);
    let zero_scale = ExecGraph {
        nodes: vec![
            ExecNode::new(1, "In", GraphNodeKind::MediaIn),
            ExecNode::new(2, "Transform", GraphNodeKind::Transform),
            ExecNode::new(3, "Out", GraphNodeKind::MediaOut),
        ],
        links: vec![ExecLink { from: 1, to: 2 }, ExecLink { from: 2, to: 3 }],
    };
    let mut zero_scale = zero_scale;
    zero_scale.nodes[1].params.scale = Param::constant(0.000_01);
    assert!(matches!(
        zero_scale.evaluate(&input, 0),
        Err(GraphError::InvalidParameter(_))
    ));
    // Non-finite translate is rejected too.
    let mut nan_tx = chain_graph(1.0);
    nan_tx.nodes[1].kind = GraphNodeKind::Transform;
    nan_tx.nodes[1].params.tx = Param::constant(f32::NAN);
    assert!(matches!(
        nan_tx.evaluate(&input, 0),
        Err(GraphError::InvalidParameter(_))
    ));

    // Blur keeps dimensions, preserves uniform images, and spreads an impulse.
    let uniform = RgbaImage::new(9, 7, [40, 80, 120, 255]);
    let blurred = blur_image(&uniform, 3);
    assert_eq!((blurred.width, blurred.height), (9, 7));
    assert_eq!(blurred, uniform);
    assert_eq!(blur_image(&uniform, 0), uniform);
    let mut dot = RgbaImage::new(5, 5, [0, 0, 0, 255]);
    dot.set_pixel(2, 2, [255, 255, 255, 255]);
    let spread = blur_image(&dot, 1);
    assert_eq!((spread.width, spread.height), (5, 5));
    assert!(spread.pixel(2, 2)[0] < 255 && spread.pixel(2, 2)[0] > 0);
    assert!(spread.pixel(2, 1)[0] > 0);
    assert!(spread.pixel(0, 0)[0] < spread.pixel(2, 2)[0]);

    // Transform: identity keeps a uniform frame, large translation moves it off-canvas to alpha 0.
    let moved = transform_image(&uniform, 0.0, 0.0, 1.0);
    assert_eq!(moved.pixel(4, 3), [40, 80, 120, 255]);
    let shifted = transform_image(&uniform, 1000.0, 0.0, 1.0);
    assert!(shifted.data.chunks_exact(4).all(|p| p[3] == 0));
    let half = transform_image(&uniform, 0.0, 0.0, 0.5);
    // Centre still maps to the source, corners fall outside the shrunk image.
    assert_eq!(half.pixel(4, 3), [40, 80, 120, 255]);
    assert_eq!(half.pixel(0, 0)[3], 0);
    let zero = transform_image(&uniform, 0.0, 0.0, 0.0);
    assert!(zero.data.iter().all(|&b| b == 0));

    // Merge composites foreground over background with clamped opacity and min dimensions.
    let fg = RgbaImage::new(4, 4, [200, 100, 0, 255]);
    let bg = RgbaImage::new(2, 2, [0, 50, 100, 255]);
    let mixed = merge_over(&fg, &bg, 0.5);
    assert_eq!((mixed.width, mixed.height), (2, 2));
    assert_eq!(mixed.pixel(0, 0), [100, 75, 50, 255]);
    assert_eq!(merge_over(&fg, &fg, 0.0).pixel(0, 0), fg.pixel(0, 0));
    assert_eq!(merge_over(&fg, &bg, 1.0).pixel(0, 0), fg.pixel(0, 0));
    assert_eq!(merge_over(&fg, &bg, 9.0).pixel(0, 0), fg.pixel(0, 0));
    assert_eq!(merge_over(&fg, &bg, -1.0).pixel(0, 0), bg.pixel(0, 0));

    // Merge node through the graph: fg is upstream (ColorCorrect output), bg is the original input.
    let mut merge_graph = ExecGraph {
        nodes: vec![
            ExecNode::new(1, "In", GraphNodeKind::MediaIn),
            ExecNode::new(2, "CC", GraphNodeKind::ColorCorrect),
            ExecNode::new(3, "Merge", GraphNodeKind::Merge),
            ExecNode::new(4, "Out", GraphNodeKind::MediaOut),
        ],
        links: vec![
            ExecLink { from: 1, to: 2 },
            ExecLink { from: 2, to: 3 },
            ExecLink { from: 3, to: 4 },
        ],
    };
    merge_graph.nodes[1].params.color.gain = 0.0;
    merge_graph.nodes[2].params.opacity = Param::constant(0.5);
    let merged = merge_graph
        .evaluate(&input, 0)
        .expect("merge graph evaluates");
    // fg (input * 0) = black; opacity 0.5 over the input -> half of input channels (rounded).
    assert_eq!(merged.pixel(0, 0), [100, 50, 25, 255]);
    merge_graph.nodes[2].params.opacity = Param::constant(f32::NAN);
    assert!(matches!(
        merge_graph.evaluate(&input, 0),
        Err(GraphError::InvalidParameter(_))
    ));
}

#[test]
fn gpu_grader_falls_back_to_cpu_and_matches_pipeline() {
    let image = RgbaImage::test_pattern(32, 18);
    let grade = ColorGrade {
        lift: 0.05,
        gamma: 0.3,
        gain: 0.8,
        offset: 0.01,
        contrast: 1.2,
        saturation: 0.7,
    };
    let expected = apply_grade_rgba(&image, &grade);

    // No GPU instance -> deterministic CPU fallback through the shared kernel.
    let cpu = grade_with_fallback(&image, &grade, None);
    assert_eq!(cpu.backend, GradeBackend::CpuFallback);
    assert!(cpu.adapter.is_none());
    assert_eq!(cpu.image, expected);

    // If this machine exposes a wgpu adapter, the GPU path must agree with the CPU reference.
    if let Some(gpu) = GpuGrader::new() {
        assert!(!gpu.adapter_name().is_empty());
        let result = grade_with_fallback(&image, &grade, Some(&gpu));
        assert_eq!(result.image.width, image.width);
        assert_eq!(result.image.height, image.height);
        match result.backend {
            GradeBackend::Gpu => {
                assert!(result.adapter.is_some());
                let max_diff = result
                    .image
                    .data
                    .iter()
                    .zip(&expected.data)
                    .map(|(a, b)| (i32::from(*a) - i32::from(*b)).unsigned_abs())
                    .max()
                    .unwrap_or(0);
                assert!(
                    max_diff <= 3,
                    "GPU vs CPU max channel difference {max_diff}"
                );
            }
            GradeBackend::CpuFallback => {
                assert_eq!(result.image, expected);
            }
        }
        // Empty frames cannot be uploaded; the grader reports failure and the wrapper falls back.
        let empty = RgbaImage::new(0, 0, [0; 4]);
        let fallback = grade_with_fallback(&empty, &grade, Some(&gpu));
        assert_eq!(fallback.backend, GradeBackend::CpuFallback);
        assert!(fallback.adapter.is_none());
    }
}

/// Phase 4 Done-when: graded viewer frame matches exported frame pixels within tolerance,
/// and project-level LUT path persists across save/load.
#[test]
#[allow(clippy::unwrap_used)]
fn viewer_matches_export_grade_and_lut_persists() {
    let dir = std::env::temp_dir().join(format!("prismlab_phase4_parity_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let png_path = dir.join("source.png");
    let src = RgbaImage::new(64, 36, [120, 140, 160, 255]);
    nle_core::images::save_image_file(&png_path, &src, nle_core::ImageFormat::Png).unwrap();

    let lut_path = dir.join("identity.cube");
    let cube = "\
LUT_3D_SIZE 2
0.0 0.0 0.0
1.0 0.0 0.0
0.0 1.0 0.0
1.0 1.0 0.0
0.0 0.0 1.0
1.0 0.0 1.0
0.0 1.0 1.0
1.0 1.0 1.0
";
    std::fs::write(&lut_path, cube).unwrap();

    let mut engine = nle_core::EditorEngine::new_empty_named("ColorParity").unwrap();
    assert_eq!(engine.import_media_paths(&[png_path]).len(), 1);
    let aid = engine.snapshot().project.media_pool[0].id;
    assert!(engine.append_media_asset(aid, 1, None).is_some());
    engine.update_selected_grade(ColorGrade {
        lift: 0.05,
        gamma: 0.1,
        gain: 1.2,
        offset: 0.02,
        contrast: 1.15,
        saturation: 1.3,
    });
    engine.load_lut_file(&lut_path).unwrap();

    // Viewer frame vs export render_timeline_frame must agree pixel-for-pixel.
    let viewer = engine.preview_frame(64, 36);
    let mut export_src =
        nle_core::export::FfmpegRenderSource::from_project(&engine.snapshot().project);
    let exported = nle_core::export::render_timeline_frame(
        &mut export_src,
        &engine.snapshot().project,
        0,
        64,
        36,
        engine.color_pipeline(),
    );
    let max_diff = viewer
        .data
        .iter()
        .zip(&exported.data)
        .map(|(a, b)| (i32::from(*a) - i32::from(*b)).unsigned_abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 1,
        "viewer vs export max channel diff {max_diff}"
    );

    // Project save/load preserves grade and lut_path.
    let proj_file = dir.join("color_parity.plp.json");
    engine.save_project_atomic(&proj_file).unwrap();
    let mut reopened = nle_core::EditorEngine::new_empty().unwrap();
    reopened.load_project_from_file(&proj_file).unwrap();
    assert_eq!(
        reopened.snapshot().project.lut_path.as_deref(),
        Some(lut_path.to_string_lossy().as_ref())
    );
    assert_eq!(
        reopened.snapshot().project.timeline.tracks[0].clips[0].grade,
        engine.snapshot().project.timeline.tracks[0].clips[0].grade
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[allow(clippy::unwrap_used)]
fn transform_opacity_crop_and_transition_affect_preview_and_export() {
    let dir =
        std::env::temp_dir().join(format!("prismlab_transform_parity_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let png = dir.join("solid_red.png");
    nle_core::images::save_image_file(
        &png,
        &RgbaImage::new(64, 36, [240, 20, 20, 255]),
        nle_core::images::ImageFormat::Png,
    )
    .unwrap();

    let mut engine = nle_core::EditorEngine::new_empty().unwrap();
    assert_eq!(
        engine.import_media_paths(std::slice::from_ref(&png)).len(),
        1
    );
    let aid = engine.snapshot().project.media_pool[0].id;
    let cid = engine.append_media_asset(aid, 1, None).unwrap();
    engine.select_clip(Some(cid));

    // Baseline red pixel.
    let base = engine.preview_frame(64, 36);
    assert!(base.pixel(32, 18)[0] > 200);

    // 50% opacity cuts brightness roughly in half against black canvas.
    let mut tr = nle_core::ClipTransform {
        opacity: 0.5,
        ..nle_core::ClipTransform::default()
    };
    engine.update_selected_transform(tr.clone());
    let half = engine.preview_frame(64, 36);
    assert!(
        half.pixel(32, 18)[0] > 80 && half.pixel(32, 18)[0] < 160,
        "expected ~50% red, got {:?}",
        half.pixel(32, 18)
    );

    // Left crop 50% makes the left pixel black while right pixel stays red.
    tr.opacity = 1.0;
    tr.crop_left = 0.5;
    engine.update_selected_transform(tr.clone());
    let cropped = engine.preview_frame(64, 36);
    assert_eq!(
        cropped.pixel(4, 18)[0],
        0,
        "cropped left margin should be black"
    );
    assert!(
        cropped.pixel(56, 18)[0] > 200,
        "uncropped right side should stay red"
    );

    // Cross Dissolve at frame 0 fades incoming clip from 0 -> 1.
    tr.crop_left = 0.0;
    engine.update_selected_transform(tr);
    engine.add_transition(1, 0, "Cross Dissolve", 12);
    engine.set_playhead(0);
    let fade = engine.preview_frame(64, 36);
    assert!(
        fade.pixel(32, 18)[0] < 180,
        "expected transition fade at frame 0, got {:?}",
        fade.pixel(32, 18)
    );

    let _ = std::fs::remove_dir_all(&dir);
}
