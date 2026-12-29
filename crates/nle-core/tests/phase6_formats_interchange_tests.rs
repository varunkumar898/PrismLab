//! Phase 6 tests: still-image import/export (PNG/JPEG/TIFF/WebP + in-crate OpenEXR / DPX 10-bit),
//! caption interchange (SRT/WebVTT/ASS), safe SVG/Lottie title rasterization, font license
//! metadata parsing, timeline interchange (EDL/FCPXML/OTIO, explicit AAF rejection), plus
//! property/fuzz-style parser hardening tests over arbitrary strings and bytes.

// Test assertions intentionally use `.expect("message")` for readable failure locations.
#![allow(clippy::expect_used)]

use nle_core::EditorEngine;
use nle_core::captions::{
    CaptionCue, CaptionError, CaptionFormat, CaptionTrack, MAX_CAPTION_BYTES, MAX_CAPTION_CUES,
    MAX_CAPTION_TEXT_CHARS, export_ass, export_captions, export_srt, export_webvtt, parse_ass,
    parse_captions, parse_srt, parse_webvtt, sample_srt,
};
use nle_core::color::RgbaImage;
use nle_core::images::{
    ExrImage, ImageError, ImageFormat, decode_dpx, decode_exr, decode_image_bytes,
    encode_dpx_rgb10, encode_exr_half, encode_exr_rgba, exr_to_rgba, load_image_file,
    save_image_file,
};
use nle_core::interchange::{
    InterchangeError, MAX_INTERCHANGE_BYTES, export_aaf, export_fcpxml, export_otio,
    import_otio_summary, parse_edl, sample_edl, write_edl,
};
use nle_core::titles::{
    TitleError, load_font_metadata, load_lottie_file, load_svg_file, parse_font_metadata,
    render_lottie, render_svg, sample_lottie, sample_svg,
};
use proptest::prelude::*;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "prismlab_p6_{tag}_{}_{counter}",
        std::process::id()
    ));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn pattern_image() -> RgbaImage {
    let mut img = RgbaImage::new(12, 8, [0, 0, 0, 255]);
    for y in 0..8_u32 {
        for x in 0..12_u32 {
            let r = (x * 20 + 10) as u8;
            let g = (y * 30 + 20) as u8;
            let b = ((x + y) * 12 + 15) as u8;
            img.set_pixel(x, y, [r, g, b, 255]);
        }
    }
    img
}

fn max_channel_diff(a: &RgbaImage, b: &RgbaImage) -> u8 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    a.data
        .iter()
        .zip(&b.data)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

#[test]
fn raster_image_formats_roundtrip_through_memory_and_files()
-> Result<(), Box<dyn std::error::Error>> {
    let image = pattern_image();
    let dir = temp_dir("raster")?;

    // Lossless formats preserve every 8-bit RGBA sample exactly.
    let lossless = [
        ("png", ImageFormat::Png, 0_u8),
        ("tiff", ImageFormat::Tiff, 0_u8),
        ("webp", ImageFormat::WebP, 0_u8),
        ("jpg", ImageFormat::Jpeg, 12_u8),
    ];
    for (ext, format, tolerance) in lossless {
        let path = dir.join(format!("pattern.{ext}"));
        save_image_file(&path, &image, format)?;
        let bytes = fs::read(&path)?;
        assert!(!bytes.is_empty(), "{ext} encode produced no bytes");
        assert_eq!(ImageFormat::from_extension(ext), Some(format));
        assert_eq!(
            ImageFormat::from_extension(&ext.to_ascii_uppercase()),
            Some(format)
        );
        assert!(!format.label().is_empty());
        let from_memory = decode_image_bytes(&bytes, format)?;
        assert_eq!((from_memory.width, from_memory.height), (12, 8));
        let from_disk = load_image_file(&path)?;
        assert_eq!(from_memory, from_disk);
        let diff = max_channel_diff(&image, &from_disk);
        assert!(
            diff <= tolerance,
            "{ext} roundtrip diff {diff} exceeds {tolerance}"
        );
        if tolerance == 0 {
            assert_eq!(from_disk, image, "{ext} must be lossless");
        }
        // Alpha is opaque for every pixel after JPEG's opaque flattening too.
        assert!(from_disk.data.chunks_exact(4).all(|px| px[3] == 255));
    }
    // Alternate extensions and RAW aliases are recognised; unknown ones are rejected.
    assert_eq!(
        ImageFormat::from_extension(".JPEG"),
        Some(ImageFormat::Jpeg)
    );
    assert_eq!(ImageFormat::from_extension("tif"), Some(ImageFormat::Tiff));
    for raw_ext in ["raw", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2"] {
        assert_eq!(
            ImageFormat::from_extension(raw_ext),
            Some(ImageFormat::Raw),
            "{raw_ext}"
        );
    }
    assert_eq!(ImageFormat::from_extension("bmp"), None);
    assert_eq!(ImageFormat::from_extension(""), None);

    // Camera RAW is reported honestly as unsupported for both import and export.
    let png_bytes = fs::read(dir.join("pattern.png"))?;
    assert!(matches!(
        decode_image_bytes(&png_bytes, ImageFormat::Raw),
        Err(ImageError::Unsupported(_))
    ));
    assert!(matches!(
        save_image_file(&dir.join("out.raw"), &image, ImageFormat::Raw),
        Err(ImageError::Unsupported(_))
    ));

    // Malformed raster data and invalid dimensions produce structured errors.
    assert!(decode_image_bytes(b"this is definitely not a png", ImageFormat::Png).is_err());
    assert!(decode_image_bytes(&[], ImageFormat::Jpeg).is_err());
    assert!(decode_image_bytes(b"RIFF", ImageFormat::WebP).is_err());
    let mut truncated_png = png_bytes.clone();
    truncated_png.truncate(truncated_png.len() / 2);
    assert!(decode_image_bytes(&truncated_png, ImageFormat::Png).is_err());
    let zero = RgbaImage::new(0, 0, [0; 4]);
    assert!(matches!(
        save_image_file(&dir.join("zero.png"), &zero, ImageFormat::Png),
        Err(ImageError::InvalidDimensions { .. })
    ));
    let mut too_many_pixels = RgbaImage::new(1, 1, [0; 4]);
    too_many_pixels.width = 20_000;
    assert!(matches!(
        save_image_file(&dir.join("huge.png"), &too_many_pixels, ImageFormat::Png),
        Err(ImageError::InvalidDimensions { .. })
    ));
    assert!(matches!(
        load_image_file(&dir.join("missing.png")),
        Err(ImageError::Io(_))
    ));
    let unknown = dir.join("pattern.bmp");
    fs::write(&unknown, &png_bytes)?;
    assert!(matches!(
        load_image_file(&unknown),
        Err(ImageError::Unsupported(_))
    ));

    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn openexr_roundtrip_preserves_hdr_half_floats_and_rejects_bad_files()
-> Result<(), Box<dyn std::error::Error>> {
    // Linear HDR EXR values above 1.0 survive HALF encoding within half-float precision.
    let exr = ExrImage {
        width: 2,
        height: 2,
        pixels: vec![
            [2.0, 0.5, 0.25, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [4.0, 0.125, 16.0, 0.5],
            [0.1, 0.2, 0.3, 1.0],
        ],
    };
    let bytes = encode_exr_half(&exr);
    assert!(bytes.len() >= 16);
    assert_eq!(&bytes[0..4], &0x0131_2f76_u32.to_le_bytes());
    assert_eq!(&bytes[4..8], &2_u32.to_le_bytes());
    let decoded = decode_exr(&bytes)?;
    assert_eq!((decoded.width, decoded.height), (2, 2));
    for (idx, (got, want)) in decoded.pixels.iter().zip(&exr.pixels).enumerate() {
        for channel in 0..4 {
            let tol = 0.002_f32.max(want[channel].abs() * 0.002);
            assert!(
                (got[channel] - want[channel]).abs() <= tol,
                "exr pixel {idx} channel {channel}: {} vs {}",
                got[channel],
                want[channel]
            );
        }
    }
    assert!(
        decoded.pixel(0, 0)[0] > 1.9,
        "HDR value must not be clamped: {:?}",
        decoded.pixel(0, 0)
    );
    assert_eq!(
        decoded.pixel(9, 9),
        [0.0; 4],
        "out-of-bounds EXR pixel reads as zero"
    );

    // RGBA8 -> EXR -> RGBA8 roundtrip goes through sRGB->linear->HALF->sRGB and stays close.
    let image = pattern_image();
    let exr_bytes = encode_exr_rgba(&image);
    let round = exr_to_rgba(&decode_exr(&exr_bytes)?);
    assert_eq!((round.width, round.height), (image.width, image.height));
    let diff = max_channel_diff(&image, &round);
    assert!(
        diff <= 3,
        "RGBA8<->EXR roundtrip drifted by {diff} code values"
    );
    let via_decode = decode_image_bytes(&exr_bytes, ImageFormat::Exr)?;
    assert_eq!(via_decode, round);

    // save_image_file / load_image_file .exr roundtrip.
    let dir = temp_dir("exr")?;
    let path = dir.join("frame.exr");
    save_image_file(&path, &image, ImageFormat::Exr)?;
    let loaded = load_image_file(&path)?;
    assert!(max_channel_diff(&image, &loaded) <= 3);
    assert_eq!(ImageFormat::from_extension("exr"), Some(ImageFormat::Exr));

    // Malformed EXR inputs are rejected with structured errors, never panics.
    assert!(matches!(decode_exr(&[]), Err(ImageError::Decode(_))));
    assert!(matches!(decode_exr(b"short"), Err(ImageError::Decode(_))));
    let mut bad_magic = exr_bytes.clone();
    bad_magic[0] ^= 0xFF;
    assert!(matches!(decode_exr(&bad_magic), Err(ImageError::Decode(_))));
    let mut bad_version = exr_bytes.clone();
    bad_version[4] = 3;
    assert!(matches!(
        decode_exr(&bad_version),
        Err(ImageError::Unsupported(_))
    ));
    let mut tiled = exr_bytes.clone();
    tiled[5] = 0x02;
    assert!(matches!(
        decode_exr(&tiled),
        Err(ImageError::Unsupported(_))
    ));
    let mut deep = exr_bytes.clone();
    deep[5] = 0x08;
    assert!(matches!(decode_exr(&deep), Err(ImageError::Unsupported(_))));
    let mut truncated_header = exr_bytes.clone();
    truncated_header.truncate(40);
    assert!(decode_exr(&truncated_header).is_err());
    let mut truncated_body = exr_bytes.clone();
    truncated_body.truncate(exr_bytes.len() - 5);
    assert!(decode_exr(&truncated_body).is_err());
    let mut negative_attr = exr_bytes.clone();
    // The first attribute starts at byte 8: name("channels\0") + type("chlist\0") + i32 size.
    let size_offset = 8 + "channels".len() + 1 + "chlist".len() + 1;
    negative_attr[size_offset..size_offset + 4].copy_from_slice(&(-1_i32).to_le_bytes());
    assert!(matches!(
        decode_exr(&negative_attr),
        Err(ImageError::Decode(_))
    ));
    // Unsupported compression id (RLE = 1).
    let comp_pos = exr_bytes
        .windows(b"compression".len())
        .position(|w| w == b"compression")
        .expect("compression attribute present");
    let mut compressed = exr_bytes.clone();
    let value_pos = comp_pos + "compression".len() + 1 + "compression".len() + 1 + 4;
    compressed[value_pos] = 1;
    assert!(matches!(
        decode_exr(&compressed),
        Err(ImageError::Unsupported(_))
    ));

    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn dpx_rgb10_roundtrip_header_and_malformed_cases() -> Result<(), Box<dyn std::error::Error>> {
    let image = pattern_image();
    let bytes = encode_dpx_rgb10(&image);
    // Fixed 2048-byte header + 4 bytes per pixel.
    assert_eq!(bytes.len(), 2048 + 12 * 8 * 4);
    assert_eq!(&bytes[0..4], b"SDPX");
    assert_eq!(
        u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        2048
    );
    assert_eq!(u16::from_be_bytes([bytes[770], bytes[771]]), 1);
    assert_eq!(
        u32::from_be_bytes([bytes[772], bytes[773], bytes[774], bytes[775]]),
        12
    );
    assert_eq!(
        u32::from_be_bytes([bytes[776], bytes[777], bytes[778], bytes[779]]),
        8
    );
    assert_eq!(bytes[836], 50);
    assert_eq!(bytes[839], 10);
    assert_eq!(u16::from_be_bytes([bytes[840], bytes[841]]), 1);

    let decoded = decode_dpx(&bytes)?;
    assert_eq!(
        decoded, image,
        "DPX 10-bit roundtrip must be lossless for 8-bit sources"
    );
    let via_decode = decode_image_bytes(&bytes, ImageFormat::Dpx)?;
    assert_eq!(via_decode, image);

    // File roundtrip.
    let dir = temp_dir("dpx")?;
    let path = dir.join("shot.dpx");
    save_image_file(&path, &image, ImageFormat::Dpx)?;
    assert_eq!(load_image_file(&path)?, image);
    assert_eq!(ImageFormat::from_extension("dpx"), Some(ImageFormat::Dpx));

    // Malformed headers / unsupported variants.
    assert!(matches!(decode_dpx(&[]), Err(ImageError::Decode(_))));
    assert!(matches!(
        decode_dpx(&[0_u8; 100]),
        Err(ImageError::Decode(_))
    ));
    let mut bad_magic = bytes.clone();
    bad_magic[0..4].copy_from_slice(b"XXXX");
    assert!(matches!(decode_dpx(&bad_magic), Err(ImageError::Decode(_))));
    let mut bad_desc = bytes.clone();
    bad_desc[836] = 51;
    assert!(matches!(
        decode_dpx(&bad_desc),
        Err(ImageError::Unsupported(_))
    ));
    let mut bad_bits = bytes.clone();
    bad_bits[839] = 8;
    assert!(matches!(
        decode_dpx(&bad_bits),
        Err(ImageError::Unsupported(_))
    ));
    let mut bad_pack = bytes.clone();
    bad_pack[840..842].copy_from_slice(&2_u16.to_be_bytes());
    assert!(matches!(
        decode_dpx(&bad_pack),
        Err(ImageError::Unsupported(_))
    ));
    let mut two_elements = bytes.clone();
    two_elements[770..772].copy_from_slice(&2_u16.to_be_bytes());
    assert!(matches!(
        decode_dpx(&two_elements),
        Err(ImageError::Unsupported(_))
    ));
    let mut zero_width = bytes.clone();
    zero_width[772..776].copy_from_slice(&0_u32.to_be_bytes());
    assert!(matches!(
        decode_dpx(&zero_width),
        Err(ImageError::InvalidDimensions { .. })
    ));
    let mut truncated = bytes.clone();
    truncated.truncate(bytes.len() - 1);
    assert!(matches!(decode_dpx(&truncated), Err(ImageError::Decode(_))));
    let mut bad_offset = bytes.clone();
    bad_offset[4..8].copy_from_slice(&(u32::MAX / 2).to_be_bytes());
    assert!(matches!(
        decode_dpx(&bad_offset),
        Err(ImageError::Decode(_))
    ));

    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn srt_webvtt_and_ass_parse_export_and_lookup() {
    // SRT sample: two cues, wrapped second cue.
    let srt = parse_srt(sample_srt()).expect("sample SRT parses");
    assert_eq!(srt.cues.len(), 2);
    assert_eq!(
        srt.cues[0],
        CaptionCue {
            start_ms: 1_000,
            end_ms: 3_500,
            text: "PrismLab sample caption".to_owned(),
        }
    );
    assert_eq!(srt.cues[1].start_ms, 4_000);
    assert_eq!(srt.cues[1].end_ms, 6_000);
    assert_eq!(srt.cues[1].text, "Second line\nwith wrap");
    // Export -> reparse is stable for SRT and WebVTT.
    assert_eq!(parse_srt(&export_srt(&srt)).expect("SRT reparse"), srt);
    let vtt_text = export_webvtt(&srt);
    assert!(vtt_text.starts_with("WEBVTT\n\n"));
    assert!(vtt_text.contains("00:00:01.000 --> 00:00:03.500"));
    assert_eq!(parse_webvtt(&vtt_text).expect("WebVTT reparse"), srt);
    // Caption format dispatch.
    assert_eq!(
        parse_captions(sample_srt(), CaptionFormat::Srt).expect("dispatch srt"),
        srt
    );
    assert_eq!(
        parse_captions(&vtt_text, CaptionFormat::WebVtt).expect("dispatch vtt"),
        srt
    );
    assert_eq!(export_captions(&srt, CaptionFormat::Srt), export_srt(&srt));
    assert_eq!(export_captions(&srt, CaptionFormat::WebVtt), vtt_text);
    assert_eq!(export_captions(&srt, CaptionFormat::Ass), export_ass(&srt));

    // Rich WebVTT: BOM, header titles, NOTE/STYLE blocks, cue settings, identifiers, short clock.
    let rich_vtt = "\u{feff}WEBVTT - Demo\nKind: captions\n\nNOTE this is a comment\nignored --> text\n\nSTYLE\n::cue { color: white }\n\nintro\n00:01.500 --> 00:02.750 align:start position:10%\nHello <b>VTT</b>\n\n01:00:00.000 --> 01:00:01.250\nLate cue\n";
    let rich = parse_webvtt(rich_vtt).expect("rich WebVTT parses");
    assert_eq!(rich.cues.len(), 2);
    assert_eq!(rich.cues[0].start_ms, 1_500);
    assert_eq!(rich.cues[0].end_ms, 2_750);
    assert_eq!(rich.cues[0].text, "Hello <b>VTT</b>");
    assert_eq!(rich.cues[1].start_ms, 3_600_000);
    assert_eq!(rich.cues[1].end_ms, 3_601_250);
    assert_eq!(rich.cues[1].text, "Late cue");

    // ASS: declared column order, override stripping, hard newline and hard space escapes.
    let ass = "[Script Info]\nTitle: Demo\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,{\\b1}Hello{\\b0}\\NWorld\\hnow\nDialogue: 0,0:00:04.00,0:00:05.25,Default,,0,0,0,,Second\n";
    let ass_track = parse_ass(ass).expect("ASS parses");
    assert_eq!(ass_track.cues.len(), 2);
    assert_eq!(ass_track.cues[0].start_ms, 1_000);
    assert_eq!(ass_track.cues[0].end_ms, 3_500);
    assert_eq!(ass_track.cues[0].text, "Hello\nWorld now");
    assert_eq!(ass_track.cues[1].start_ms, 4_000);
    assert_eq!(ass_track.cues[1].end_ms, 5_250);
    // Export -> reparse keeps centisecond-accurate timings and newline text.
    let exported_ass = export_ass(&ass_track);
    assert!(exported_ass.contains("[Events]"));
    assert!(
        exported_ass
            .contains("Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,Hello\\NWorld now")
    );
    let reparsed_ass = parse_ass(&exported_ass).expect("exported ASS reparses");
    assert_eq!(reparsed_ass, ass_track);
    assert_eq!(
        parse_captions(&exported_ass, CaptionFormat::Ass).expect("dispatch ass"),
        ass_track
    );
    // Custom Format column order (Text before Start/End, extra column ignored).
    let custom = "[Events]\nFormat: Layer, Style, Text, Start, End\nDialogue: 0,Default,Reordered,0:00:02.00,0:00:02.50\n";
    let custom_track = parse_ass(custom).expect("custom ASS Format parses");
    assert_eq!(custom_track.cues.len(), 1);
    assert_eq!(custom_track.cues[0].text, "Reordered");
    assert_eq!(
        (custom_track.cues[0].start_ms, custom_track.cues[0].end_ms),
        (2_000, 2_500)
    );
    // ASS file with no [Events] section or unknown sections parses as an empty track.
    assert!(
        parse_ass("[Script Info]\nTitle: x\n")
            .expect("empty ASS")
            .cues
            .is_empty()
    );

    // Empty documents are valid and yield no cues.
    assert!(parse_srt("").expect("empty SRT").cues.is_empty());
    assert!(parse_srt("\n\n").expect("blank SRT").cues.is_empty());
    assert!(
        parse_webvtt("WEBVTT\n\n")
            .expect("empty WebVTT")
            .cues
            .is_empty()
    );
    assert!(parse_ass("").expect("empty ASS").cues.is_empty());

    // Half-open [start, end) lookup and frame conversion.
    assert_eq!(srt.lookup(0), None);
    assert_eq!(srt.lookup(999), None);
    assert_eq!(
        srt.lookup(1_000).map(|c| c.text.as_str()),
        Some("PrismLab sample caption")
    );
    assert_eq!(
        srt.lookup(3_499).map(|c| c.text.as_str()),
        Some("PrismLab sample caption")
    );
    assert_eq!(srt.lookup(3_500), None);
    assert_eq!(
        srt.lookup(4_000).map(|c| c.text.as_str()),
        Some("Second line\nwith wrap")
    );
    assert_eq!(
        srt.lookup(5_999).map(|c| c.text.as_str()),
        Some("Second line\nwith wrap")
    );
    assert_eq!(srt.lookup(6_000), None);
    assert_eq!(srt.lookup_frame(0, 24), None);
    assert_eq!(
        srt.lookup_frame(24, 24).map(|c| c.text.as_str()),
        Some("PrismLab sample caption")
    );
    assert_eq!(
        srt.lookup_frame(83, 24).map(|c| c.text.as_str()),
        Some("PrismLab sample caption")
    );
    assert_eq!(srt.lookup_frame(84, 24), None);
    assert_eq!(
        srt.lookup_frame(96, 24).map(|c| c.text.as_str()),
        Some("Second line\nwith wrap")
    );
    assert_eq!(srt.lookup_frame(-1, 24), None);
    assert_eq!(srt.lookup_frame(24, 0), None);
    // Zero-length cue is never active under half-open semantics.
    let instantaneous = CaptionTrack {
        cues: vec![CaptionCue {
            start_ms: 500,
            end_ms: 500,
            text: "blink".to_owned(),
        }],
    };
    assert_eq!(instantaneous.lookup(500), None);
}

#[test]
fn caption_parsers_reject_malformed_and_oversized_inputs() {
    // Syntactically invalid timings.
    for bad in [
        "1\nnot a timing line\n",
        "1\n00:00:00,000 --> \n",
        "1\n00:00:00,000 -> 00:00:01,000\ntext\n",
        "1\n00:00:00,000 --> 00:61:00,000\ntext\n",
        "1\n00:00:60,000 --> 00:01:00,000\ntext\n",
        "1\n00:00:00,000 --> 00:00:01,000\ntext\n\n2\nbad timing\ntext\n",
        "00:00:00,000 --> 00:00:01,000\nx\n\n2\ngarbage\n",
    ] {
        assert!(
            matches!(parse_srt(bad), Err(CaptionError::Syntax { .. })),
            "SRT should reject: {bad:?}"
        );
    }
    // Out-of-range cues (end before start), including the zero-length timing on the same line.
    for bad in [
        "1\n00:00:05,000 --> 00:00:04,000\ntext\n",
        "00:00:02,000 --> 00:00:01,000\nx\n",
    ] {
        assert!(
            matches!(parse_srt(bad), Err(CaptionError::InvalidRange { .. })),
            "SRT should reject range: {bad:?}"
        );
    }
    // WebVTT requires the WEBVTT header as the first non-empty line.
    assert!(matches!(
        parse_webvtt("00:00:00.000 --> 00:00:01.000\nx\n"),
        Err(CaptionError::Syntax { .. })
    ));
    assert!(matches!(
        parse_webvtt("hello\n\n00:00:00.000 --> 00:00:01.000\nx\n"),
        Err(CaptionError::Syntax { .. })
    ));
    assert!(matches!(
        parse_webvtt("WEBVTT\n\n00:00:02.000 --> 00:00:01.000\nx\n"),
        Err(CaptionError::InvalidRange { .. })
    ));
    // ASS malformed dialogue lines.
    assert!(matches!(
        parse_ass("[Events]\nDialogue: 0,0:00:01.00,0:00:02.00\n"),
        Err(CaptionError::Syntax { .. })
    ));
    assert!(matches!(
        parse_ass("[Events]\nDialogue: 0,bad,0:00:02.00,Default,,0,0,0,,x\n"),
        Err(CaptionError::Syntax { .. })
    ));
    assert!(matches!(
        parse_ass("[Events]\nDialogue: 0,0:00:02.00,0:00:01.00,Default,,0,0,0,,x\n"),
        Err(CaptionError::InvalidRange { .. })
    ));
    // Cue text over the per-cue character limit.
    let huge_text = "a".repeat(MAX_CAPTION_TEXT_CHARS + 1);
    let huge_cue = format!("1\n00:00:00,000 --> 00:00:01,000\n{huge_text}\n");
    assert!(matches!(
        parse_srt(&huge_cue),
        Err(CaptionError::Syntax { .. })
    ));
    // Cue count over MAX_CAPTION_CUES.
    let mut too_many = String::with_capacity((MAX_CAPTION_CUES + 1) * 38);
    for _ in 0..=MAX_CAPTION_CUES {
        too_many.push_str("00:00:00,000 --> 00:00:00,001\nx\n\n");
    }
    assert!(too_many.len() < MAX_CAPTION_BYTES);
    assert!(matches!(
        parse_srt(&too_many),
        Err(CaptionError::TooManyCues)
    ));
    // Whole-file byte limit.
    let oversized = " ".repeat(MAX_CAPTION_BYTES + 1);
    assert!(matches!(
        parse_srt(&oversized),
        Err(CaptionError::TooLarge { bytes, limit })
            if bytes == MAX_CAPTION_BYTES + 1 && limit == MAX_CAPTION_BYTES
    ));
    assert!(matches!(
        parse_webvtt(&oversized),
        Err(CaptionError::TooLarge { .. })
    ));
    assert!(matches!(
        parse_ass(&oversized),
        Err(CaptionError::TooLarge { .. })
    ));
}

#[test]
fn svg_and_lottie_titles_rasterize_and_reject_unsafe_markup()
-> Result<(), Box<dyn std::error::Error>> {
    // Built-in sample SVG: opaque background, red circle centre, white rect corner, text glyphs.
    let svg = render_svg(sample_svg(), 160, 90)?;
    assert_eq!((svg.width, svg.height), (160, 90));
    assert_eq!(svg.data.len(), 160 * 90 * 4);
    assert_eq!(svg.pixel(0, 0), [0x10, 0x18, 0x20, 255]);
    assert_eq!(svg.pixel(80, 45), [0xe5, 0x48, 0x4d, 255]);
    assert_eq!(svg.pixel(22, 24), [255, 255, 255, 255]);
    // The PRISMLAB text area contains non-background light pixels.
    let text_pixels = (55..86)
        .flat_map(|y| (20..100).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let p = svg.pixel(x, y);
            p[0] > 180 && p[1] > 180 && p[2] > 180
        })
        .count();
    assert!(
        text_pixels > 20,
        "expected rendered text glyph pixels, got {text_pixels}"
    );

    // Transparent canvas with shapes and viewBox scaling (10x10 user units -> 20x20 pixels).
    let flat = render_svg(
        "<svg viewBox=\"0 0 10 10\"><rect x=\"0\" y=\"0\" width=\"10\" height=\"10\" fill=\"#f00\"/></svg>",
        20,
        20,
    )?;
    assert!(flat.data.chunks_exact(4).all(|p| p == [255, 0, 0, 255]));
    let shape_mix = render_svg(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"40\"><circle cx=\"10\" cy=\"10\" r=\"5\" fill=\"blue\"/><ellipse cx=\"30\" cy=\"10\" rx=\"5\" ry=\"3\" fill=\"#00ff00\"/><line x1=\"0\" y1=\"30\" x2=\"39\" y2=\"30\" stroke=\"white\" stroke-width=\"2\"/><polygon points=\"5,35 15,35 10,39\" fill=\"yellow\"/></svg>",
        40,
        40,
    )?;
    assert_eq!(shape_mix.pixel(10, 10), [0, 0, 255, 255]);
    assert_eq!(shape_mix.pixel(30, 10), [0, 255, 0, 255]);
    assert_eq!(shape_mix.pixel(20, 30), [255, 255, 255, 255]);
    assert_eq!(shape_mix.pixel(10, 37), [255, 255, 0, 255]);
    assert_eq!(
        shape_mix.pixel(0, 0)[3],
        0,
        "unpainted SVG pixels stay transparent"
    );

    // Unsafe or malformed SVG subsets are rejected, not silently rendered.
    for (bad, expected) in [
        ("<svg><script>alert(1)</script></svg>", "unsafe"),
        (
            "<svg><foreignObject><div>x</div></foreignObject></svg>",
            "unsafe",
        ),
        ("<svg><image href=\"file:///etc/passwd\"/></svg>", "unsafe"),
        ("<svg><use href=\"#x\"/></svg>", "unsafe"),
        ("<rect width=\"10\" height=\"10\"/>", "noroot"),
        ("<svg><rect></svg>", "malformed"),
        ("", "noroot"),
    ] {
        let result = render_svg(bad, 32, 32);
        assert!(
            result.is_err(),
            "bad SVG ({expected}) unexpectedly rendered: {bad}"
        );
    }
    assert!(matches!(
        render_svg("<svg><script>alert(1)</script></svg>", 32, 32),
        Err(TitleError::Unsupported(_))
    ));
    assert!(matches!(
        render_svg("<rect/>", 32, 32),
        Err(TitleError::Xml(_))
    ));
    assert!(matches!(
        render_svg(sample_svg(), 0, 90),
        Err(TitleError::InvalidDimensions(0, 90))
    ));
    assert!(matches!(
        render_svg(sample_svg(), 4097, 90),
        Err(TitleError::InvalidDimensions(4097, 90))
    ));

    // Lottie sample: background solid + green rectangle shape layer on top.
    let lottie = render_lottie(sample_lottie(), 160, 90)?;
    assert_eq!((lottie.width, lottie.height), (160, 90));
    assert_eq!(lottie.pixel(0, 0), [16, 32, 48, 255]);
    let center = lottie.pixel(80, 45);
    assert!(
        center[1] > 180 && center[0] < 80 && center[2] > 100,
        "center {center:?}"
    );
    assert_eq!(center[3], 255);
    assert_eq!(
        lottie.pixel(5, 5),
        [16, 32, 48, 255],
        "outside the shape shows background"
    );
    // Empty layer list is a valid transparent frame.
    let empty = render_lottie("{\"w\":10,\"h\":10,\"layers\":[]}", 10, 10)?;
    assert!(empty.data.iter().all(|&b| b == 0));
    // Unsupported image layers, malformed JSON, missing layers, and bad dimensions are rejected.
    assert!(matches!(
        render_lottie("{\"w\":10,\"h\":10,\"layers\":[{\"ty\":2}]}", 10, 10),
        Err(TitleError::Unsupported(_))
    ));
    assert!(matches!(
        render_lottie("{ not json", 10, 10),
        Err(TitleError::Json(_))
    ));
    assert!(matches!(
        render_lottie("{\"w\":10,\"h\":10}", 10, 10),
        Err(TitleError::Json(_))
    ));
    assert!(matches!(
        render_lottie("[]", 10, 10),
        Err(TitleError::Json(_))
    ));
    assert!(matches!(
        render_lottie(sample_lottie(), 0, 10),
        Err(TitleError::InvalidDimensions(0, 10))
    ));
    assert!(matches!(
        render_lottie(sample_lottie(), 10, 5000),
        Err(TitleError::InvalidDimensions(10, 5000))
    ));

    // File loaders apply size limits and surface I/O errors.
    let dir = temp_dir("titles")?;
    let svg_path = dir.join("title.svg");
    fs::write(&svg_path, sample_svg())?;
    assert_eq!(load_svg_file(&svg_path, 160, 90)?, svg);
    let lottie_path = dir.join("title.json");
    fs::write(&lottie_path, sample_lottie())?;
    assert_eq!(load_lottie_file(&lottie_path, 160, 90)?, lottie);
    assert!(matches!(
        load_svg_file(&dir.join("missing.svg"), 16, 16),
        Err(TitleError::Io(_))
    ));
    assert!(matches!(
        load_lottie_file(&dir.join("missing.json"), 16, 16),
        Err(TitleError::Io(_))
    ));
    let big_svg = dir.join("big.svg");
    fs::write(&big_svg, vec![b' '; 4 * 1024 * 1024 + 1])?;
    assert!(matches!(
        load_svg_file(&big_svg, 16, 16),
        Err(TitleError::TooLarge(_))
    ));
    assert!(matches!(
        render_svg(&" ".repeat(4 * 1024 * 1024 + 1), 16, 16),
        Err(TitleError::TooLarge(_))
    ));
    assert!(matches!(
        render_lottie(&" ".repeat(4 * 1024 * 1024 + 1), 16, 16),
        Err(TitleError::TooLarge(_))
    ));

    fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Builds a minimal little-endian SFNT font containing one `name` table with the given
/// `(nameID, UTF-16BE string)` entries under Windows English (platform 3, language 0x0409).
fn build_test_font(entries: &[(u16, &str)]) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut records = Vec::new();
    for (name_id, text) in entries {
        let encoded: Vec<u8> = text
            .encode_utf16()
            .flat_map(|unit| unit.to_be_bytes())
            .collect();
        let offset = strings.len();
        strings.extend_from_slice(&encoded);
        records.extend_from_slice(&3_u16.to_be_bytes()); // platformID: Windows
        records.extend_from_slice(&1_u16.to_be_bytes()); // encodingID: Unicode BMP
        records.extend_from_slice(&0x0409_u16.to_be_bytes()); // languageID: en-US
        records.extend_from_slice(&name_id.to_be_bytes());
        records.extend_from_slice(&(encoded.len() as u16).to_be_bytes());
        records.extend_from_slice(&(offset as u16).to_be_bytes());
    }
    let mut name_table = Vec::new();
    name_table.extend_from_slice(&0_u16.to_be_bytes()); // format 0
    name_table.extend_from_slice(&(entries.len() as u16).to_be_bytes());
    name_table.extend_from_slice(&((6 + records.len()) as u16).to_be_bytes());
    name_table.extend_from_slice(&records);
    name_table.extend_from_slice(&strings);

    let mut font = Vec::new();
    font.extend_from_slice(&0x0001_0000_u32.to_be_bytes()); // sfnt version 1.0
    font.extend_from_slice(&1_u16.to_be_bytes()); // numTables
    font.extend_from_slice(&[0_u8; 6]); // searchRange/entrySelector/rangeShift
    font.extend_from_slice(b"name");
    font.extend_from_slice(&0_u32.to_be_bytes()); // checksum
    font.extend_from_slice(&28_u32.to_be_bytes()); // offset (12 + 16)
    font.extend_from_slice(&(name_table.len() as u32).to_be_bytes());
    font.extend_from_slice(&name_table);
    font
}

#[test]
fn font_metadata_extracts_license_and_warns_when_unclear() -> Result<(), Box<dyn std::error::Error>>
{
    // Open-licensed font: all five name IDs parsed, no review warning.
    let font = build_test_font(&[
        (0, "Copyright 2026 Prism Test Authors"),
        (1, "Prism Test Sans"),
        (4, "Prism Test Sans Regular"),
        (13, "SIL Open Font License 1.1"),
        (14, "https://openfontlicense.org"),
    ]);
    let meta = parse_font_metadata(&font)?;
    assert_eq!(meta.family, "Prism Test Sans");
    assert_eq!(meta.full_name, "Prism Test Sans Regular");
    assert_eq!(meta.copyright, "Copyright 2026 Prism Test Authors");
    assert_eq!(meta.license, "SIL Open Font License 1.1");
    assert_eq!(meta.license_url, "https://openfontlicense.org");
    assert!(!meta.requires_license_review);
    assert_eq!(meta.license_warning(), None);

    // Missing license string -> review required and explicit warning.
    let unlicensed = parse_font_metadata(&build_test_font(&[(1, "Mystery Font"), (4, "Mystery")]))?;
    assert_eq!(unlicensed.family, "Mystery Font");
    assert!(unlicensed.license.is_empty());
    assert!(unlicensed.requires_license_review);
    let warning = unlicensed.license_warning().unwrap_or_default();
    assert!(
        warning.contains("Mystery Font") && warning.contains("no embedded license"),
        "{warning}"
    );
    // Missing family falls back to full name.
    let no_family = parse_font_metadata(&build_test_font(&[(4, "Only Full Name")]))?;
    assert_eq!(no_family.family, "Only Full Name");

    // Proprietary / unclear license strings trigger review.
    for text in [
        "All rights reserved",
        "License: All Rights Reserved by Corp",
        "Unknown",
        "Not specified",
    ] {
        let meta = parse_font_metadata(&build_test_font(&[(1, "Restricted"), (13, text)]))?;
        assert!(meta.requires_license_review, "'{text}' must require review");
        let warning = meta.license_warning().unwrap_or_default();
        assert!(
            warning.contains("Restricted") && warning.contains("not confirmed open"),
            "{warning}"
        );
    }

    // Malformed fonts.
    assert!(matches!(parse_font_metadata(&[]), Err(TitleError::Font(_))));
    assert!(matches!(
        parse_font_metadata(&font[..8]),
        Err(TitleError::Font(_))
    ));
    let mut bad_sig = font.clone();
    bad_sig[0..4].copy_from_slice(b"XXXX");
    assert!(matches!(
        parse_font_metadata(&bad_sig),
        Err(TitleError::Font(_))
    ));
    let mut no_name_table = font.clone();
    no_name_table[12..16].copy_from_slice(b"cmap");
    assert!(matches!(
        parse_font_metadata(&no_name_table),
        Err(TitleError::Font(_))
    ));
    let mut truncated_dir = font.clone();
    truncated_dir.truncate(16);
    assert!(matches!(
        parse_font_metadata(&truncated_dir),
        Err(TitleError::Font(_))
    ));
    let mut out_of_bounds = font.clone();
    let len = out_of_bounds.len();
    out_of_bounds[20..24].copy_from_slice(&(len as u32 + 100).to_be_bytes());
    assert!(matches!(
        parse_font_metadata(&out_of_bounds),
        Err(TitleError::Font(_))
    ));
    let mut too_many_tables = font.clone();
    too_many_tables[4..6].copy_from_slice(&600_u16.to_be_bytes());
    assert!(matches!(
        parse_font_metadata(&too_many_tables),
        Err(TitleError::Font(_))
    ));
    // A name table with count larger than the available records stops cleanly.
    let mut truncated_count = font.clone();
    let count_pos = 28 + 2;
    truncated_count[count_pos..count_pos + 2].copy_from_slice(&50_u16.to_be_bytes());
    let graceful = parse_font_metadata(&truncated_count)?;
    assert_eq!(graceful.family, "Prism Test Sans");

    // File loading and I/O errors.
    let dir = temp_dir("font")?;
    let font_path = dir.join("test.ttf");
    fs::write(&font_path, &font)?;
    assert_eq!(load_font_metadata(&font_path)?, meta);
    assert!(matches!(
        load_font_metadata(&dir.join("missing.ttf")),
        Err(TitleError::Io(_))
    ));

    fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn edl_fcpxml_otio_interchange_roundtrips_and_aaf_is_explicitly_unsupported()
-> Result<(), Box<dyn std::error::Error>> {
    // Built-in sample EDL parses with exact frame math at 24 fps.
    let edl = parse_edl(sample_edl(), 24)?;
    assert_eq!(edl.title, "PRISMLAB SAMPLE");
    assert_eq!(edl.fps, 24);
    assert_eq!(edl.events.len(), 2);
    let first = &edl.events[0];
    assert_eq!(first.number, 1);
    assert_eq!(first.reel, "AX");
    assert_eq!(first.track, "V");
    assert_eq!(first.transition, "C");
    assert_eq!((first.source_in, first.source_out), (0, 48));
    assert_eq!((first.record_in, first.record_out), (86_400, 86_448));
    let second = &edl.events[1];
    assert_eq!(second.number, 2);
    assert_eq!(second.track, "A");
    assert_eq!((second.source_in, second.source_out), (0, 72));
    assert_eq!((second.record_in, second.record_out), (86_400, 86_472));
    // Re-parsing the same sample at 25 fps rescales frame counts (1 second = 25 frames).
    let edl25 = parse_edl(sample_edl(), 25)?;
    assert_eq!(edl25.events[0].source_out, 50);
    assert_eq!(edl25.events[0].record_in, 90_000);

    // Comments, FCM lines, lowercase TITLE and blank lines are tolerated.
    let annotated = parse_edl(
        "TITLE: My Cut\nFCM: DROP FRAME\n* comment\n@ note\n\n001 REEL1 V C 01:00:00:00 01:00:01:00 00:00:00:00 00:00:01:00\n",
        24,
    )?;
    assert_eq!(annotated.title, "My Cut");
    assert_eq!(annotated.events.len(), 1);
    assert_eq!(annotated.events[0].record_out, 24);
    // Empty input yields an empty EDL.
    let empty = parse_edl("", 24)?;
    assert!(empty.events.is_empty());

    // Malformed EDLs are rejected with line numbers.
    assert!(matches!(
        parse_edl(sample_edl(), 0),
        Err(InterchangeError::Syntax { line: 0, .. })
    ));
    assert!(matches!(
        parse_edl("001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00\n", 24),
        Err(InterchangeError::Syntax { .. })
    ));
    assert!(matches!(
        parse_edl(
            "001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00\n",
            0
        ),
        Err(InterchangeError::Syntax { .. })
    ));
    assert!(matches!(
        parse_edl(
            "1x AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:01:00\n",
            24
        ),
        Err(InterchangeError::Syntax { .. })
    ));
    assert!(matches!(
        parse_edl(
            "001 AX V C 00:00:00:00 00:00:01:00 00:00:00:00 00:00:60:00\n",
            24
        ),
        Err(InterchangeError::Syntax { .. })
    ));
    assert!(matches!(
        parse_edl(
            "001 AX V C 00:00:02:00 00:00:01:00 00:00:00:00 00:00:01:00\n",
            24
        ),
        Err(InterchangeError::Syntax { .. })
    ));
    assert!(matches!(
        parse_edl(
            "001 AX V C 00:00:00:00 00:00:01:00 00:00:02:00 00:00:01:00\n",
            24
        ),
        Err(InterchangeError::Syntax { .. })
    ));
    // Timecodes with a frame field >= fps are invalid.
    assert!(matches!(
        parse_edl(
            "001 AX V C 00:00:00:24 00:00:01:00 00:00:00:00 00:00:01:00\n",
            24
        ),
        Err(InterchangeError::Syntax { .. })
    ));
    // Oversized EDL text is rejected before parsing.
    let oversized = " ".repeat(MAX_INTERCHANGE_BYTES + 1);
    assert!(matches!(
        parse_edl(&oversized, 24),
        Err(InterchangeError::TooLarge { bytes, limit })
            if bytes == MAX_INTERCHANGE_BYTES + 1 && limit == MAX_INTERCHANGE_BYTES
    ));

    // Engine demo project exports EDL / FCPXML / OTIO and re-imports cleanly.
    let engine = EditorEngine::new_demo()?;
    let snapshot = engine.snapshot();
    let project = (*snapshot.project).clone();
    let fps = project.timeline.fps;
    assert!(fps > 0);
    let total_clips: usize = project
        .timeline
        .tracks
        .iter()
        .map(|track| track.clips.len())
        .sum();
    assert!(total_clips > 0, "demo project should contain clips");

    let edl_text = write_edl(&project);
    assert!(edl_text.starts_with(&format!("TITLE: {}\nFCM: NON-DROP FRAME\n", project.name)));
    let written = parse_edl(&edl_text, fps)?;
    assert_eq!(written.title, project.name);
    assert_eq!(written.events.len(), total_clips);
    for (idx, event) in written.events.iter().enumerate() {
        assert_eq!(event.number as usize, idx + 1);
        assert!(!event.reel.is_empty() && event.reel.len() <= 8);
        assert!(matches!(event.track.as_str(), "V" | "A"));
        assert_eq!(event.transition, "C");
        assert!(event.source_out >= event.source_in);
        assert!(event.record_out >= event.record_in);
        assert_eq!(
            event.source_out - event.source_in,
            event.record_out - event.record_in
        );
    }

    // FCPXML 1.9: well-formed XML, escaped names, and the expected structural elements.
    let fcpxml = export_fcpxml(&project);
    assert!(fcpxml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(fcpxml.contains("<fcpxml version=\"1.9\">"));
    assert!(fcpxml.contains("<!DOCTYPE fcpxml>"));
    assert!(fcpxml.contains("<resources>"));
    assert!(fcpxml.contains("<format id=\"r1\""));
    assert!(fcpxml.contains("<asset-clip "));
    assert!(fcpxml.contains("</fcpxml>"));
    let mut reader = Reader::from_str(&fcpxml);
    let mut element_count = 0_usize;
    loop {
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(_) | Event::Empty(_)) => element_count += 1,
            Ok(_) => {}
            Err(err) => return Err(format!("FCPXML is not well-formed XML: {err}").into()),
        }
    }
    assert!(element_count >= 6);
    let mut special = project.clone();
    special.name = "A&B <Cut> \"1\"".to_owned();
    let special_xml = export_fcpxml(&special);
    assert!(special_xml.contains("A&amp;B &lt;Cut&gt; &quot;1&quot;"));
    assert!(!special_xml.contains("<Cut>"));
    let mut special_reader = Reader::from_str(&special_xml);
    loop {
        match special_reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => return Err(format!("escaped FCPXML is not well-formed: {err}").into()),
        }
    }

    // OpenTimelineIO JSON export and summary import.
    let otio = export_otio(&project);
    let parsed_json: serde_json::Value = serde_json::from_str(&otio)?;
    assert_eq!(parsed_json["OTIO_SCHEMA"], "Timeline.1");
    assert_eq!(parsed_json["name"], project.name);
    assert_eq!(parsed_json["tracks"]["OTIO_SCHEMA"], "Stack.1");
    assert_eq!(
        parsed_json["tracks"]["children"]
            .as_array()
            .map_or(0, Vec::len),
        project.timeline.tracks.len()
    );
    let summary = import_otio_summary(&otio)?;
    assert_eq!(summary.name, project.name);
    assert_eq!(summary.fps, fps);
    assert_eq!(summary.track_count, project.timeline.tracks.len());
    assert_eq!(summary.clip_count, total_clips);
    // Compatible third-party OTIO JSON summary.
    let foreign = import_otio_summary(
        r#"{"OTIO_SCHEMA":"Timeline.1","name":"Foreign","global_start_time":{"rate":23.976,"value":0},"tracks":{"children":[{"children":[{"OTIO_SCHEMA":"Clip.1"},{"OTIO_SCHEMA":"Clip.1"}]},{"children":[]}]}}"#,
    )?;
    assert_eq!(foreign.name, "Foreign");
    assert_eq!(foreign.fps, 24);
    assert_eq!(foreign.track_count, 2);
    assert_eq!(foreign.clip_count, 2);
    // Invalid OTIO documents.
    assert!(matches!(
        import_otio_summary("not json"),
        Err(InterchangeError::Json(_))
    ));
    assert!(matches!(
        import_otio_summary("{}"),
        Err(InterchangeError::Unsupported(_))
    ));
    assert!(matches!(
        import_otio_summary(r#"{"OTIO_SCHEMA":"Clip.1"}"#),
        Err(InterchangeError::Unsupported(_))
    ));
    assert!(matches!(
        import_otio_summary(&" ".repeat(MAX_INTERCHANGE_BYTES + 1)),
        Err(InterchangeError::TooLarge { .. })
    ));

    // AAF export is explicitly rejected instead of emitting an invalid file.
    match export_aaf(&project) {
        Err(InterchangeError::Unsupported(message)) => {
            assert!(
                message.contains("AAF"),
                "message should name AAF: {message}"
            );
        }
        other => return Err(format!("expected AAF Unsupported error, got {other:?}").into()),
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn fuzz_text_parsers_never_panic(input in any::<String>()) {
        let _ = nle_core::color::Lut3d::parse_cube(&input);
        let _ = nle_core::color::Lut3d::parse_3dl(&input);
        let _ = parse_srt(&input);
        let _ = parse_webvtt(&input);
        let _ = parse_ass(&input);
        let _ = parse_captions(&input, CaptionFormat::Srt);
        let _ = parse_captions(&input, CaptionFormat::WebVtt);
        let _ = parse_captions(&input, CaptionFormat::Ass);
        let _ = parse_edl(&input, 24);
        let _ = import_otio_summary(&input);
        let _ = render_svg(&input, 16, 16);
        let _ = render_lottie(&input, 16, 16);
    }

    #[test]
    fn fuzz_binary_parsers_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..4096)) {
        let _ = decode_exr(&bytes);
        let _ = decode_dpx(&bytes);
        let _ = parse_font_metadata(&bytes);
        let _ = decode_image_bytes(&bytes, ImageFormat::Png);
        let _ = decode_image_bytes(&bytes, ImageFormat::Jpeg);
        let _ = decode_image_bytes(&bytes, ImageFormat::WebP);
        let _ = nle_core::audio::parse_wav(&bytes);
        if !bytes.is_empty() {
            let _ = parse_edl(&String::from_utf8_lossy(&bytes), 24);
        }
    }

    #[test]
    fn fuzz_wav_and_edl_mutations_never_panic(
        text in "[A-Za-z0-9:.,<>\\-\\n ]{0,400}",
        seed in any::<u64>(),
    ) {
        let _ = parse_srt(&text);
        let _ = parse_edl(&text, (seed % 61) as u32);
        let mut bytes = Vec::with_capacity(64);
        let mut state = seed | 1;
        for _ in 0..64 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            bytes.push((state >> 33) as u8);
        }
        if bytes.len() >= 4 {
            bytes[0..4].copy_from_slice(b"SDPX");
        }
        let _ = decode_dpx(&bytes);
        if bytes.len() >= 4 {
            bytes[0..4].copy_from_slice(b"RIFF");
        }
        let _ = decode_exr(&bytes);
        let _ = nle_core::audio::parse_wav(&bytes);
    }

    #[test]
    fn exr_half_encode_decode_roundtrip_property(
        width in 1_u32..=6,
        height in 1_u32..=6,
        seed in any::<u32>(),
    ) {
        let count = (width * height) as usize;
        let mut state = seed | 1;
        let mut pixels = Vec::with_capacity(count);
        for _ in 0..count {
            let mut next = || {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                // Values in [0, 8): half precision is exact enough for a 0.5% relative tolerance.
                (state >> 8) as f32 / (1_u32 << 24) as f32 * 8.0
            };
            pixels.push([next(), next(), next(), next()]);
        }
        let source = ExrImage { width, height, pixels };
        let bytes = encode_exr_half(&source);
        let decoded = decode_exr(&bytes).map_err(|e| TestCaseError::fail(format!("decode failed: {e}")))?;
        prop_assert_eq!((decoded.width, decoded.height), (width, height));
        prop_assert_eq!(decoded.pixels.len(), source.pixels.len());
        for (got, want) in decoded.pixels.iter().zip(&source.pixels) {
            for c in 0..4 {
                let tol = 0.002_f32.max(want[c].abs() * 0.002);
                prop_assert!(
                    (got[c] - want[c]).abs() <= tol,
                    "channel {} mismatch: {} vs {} (tol {})",
                    c,
                    got[c],
                    want[c],
                    tol
                );
            }
        }
    }

    #[test]
    fn dpx_encode_decode_roundtrip_property(
        width in 1_u32..=8,
        height in 1_u32..=8,
        pixels in prop::collection::vec(prop::array::uniform3(any::<u8>()), 1..=64),
    ) {
        let image = RgbaImage::new(width, height, [0, 0, 0, 255]);
        let mut image = image;
        let count = (width * height) as usize;
        for i in 0..count {
            let rgb = pixels[i % pixels.len()];
            let x = (i as u32) % width;
            let y = (i as u32) / width;
            image.set_pixel(x, y, [rgb[0], rgb[1], rgb[2], 255]);
        }
        let bytes = encode_dpx_rgb10(&image);
        let decoded = decode_dpx(&bytes).map_err(|e| TestCaseError::fail(format!("decode failed: {e}")))?;
        prop_assert_eq!(decoded, image);
    }

    #[test]
    fn caption_export_reparse_roundtrip_property(
        cues in prop::collection::vec(
            (
                0_u64..120_000,
                1_u64..5_000,
                "[A-Za-z0-9,]{1,20}( [A-Za-z0-9,]{1,10}){0,3}"
            ),
            0..12,
        )
    ) {
        let track = CaptionTrack {
            cues: cues
                .iter()
                .map(|(start, dur, text)| CaptionCue {
                    start_ms: *start,
                    end_ms: *start + *dur,
                    text: text.clone(),
                })
                .collect(),
        };
        let srt = export_srt(&track);
        let srt_back = parse_srt(&srt);
        prop_assert!(srt_back.is_ok(), "SRT reparse failed: {srt_back:?}");
        if let Ok(back) = srt_back {
            prop_assert_eq!(back, track.clone());
        }
        let vtt = export_webvtt(&track);
        let vtt_back = parse_webvtt(&vtt);
        prop_assert!(vtt_back.is_ok(), "WebVTT reparse failed: {vtt_back:?}");
        if let Ok(back) = vtt_back {
            prop_assert_eq!(back, track);
        }
    }
}
